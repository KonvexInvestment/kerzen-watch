//! Bilder ohne Fenster zum Ansehen (nur Test, von Hand gestartet):
//! `cargo test -p kerzen-watch -- --ignored snapshot` zeichnet jede Datei
//! unter `fixtures/real/` offscreen wie im Fenster, mit und ohne
//! Fadenkreuz, und legt PPM-Bilder unter `captures/s4/` ab. Beide Ordner
//! sind lokal und ignoriert; es öffnet sich kein Fenster. Größen: Mac,
//! Windows und die Mindestgröße bei 1,5 („schmal“, ganz herausgezoomt, das
//! Fadenkreuz zeigt einen Zeitraum).

use std::io::Write;
use std::path::Path;

use kw_core::{Input, Navigator, chart_scene};
use kw_render::{Headless, Offscreen, Palette, Renderer, TARGET_FORMAT};

use crate::chart::{Axes, Chart};

fn write_ppm(path: &Path, image: &kw_render::Image) {
    let mut out = Vec::with_capacity(image.pixels.len() * 3 + 32);
    write!(out, "P6\n{} {}\n255\n", image.width, image.height).unwrap();
    for p in &image.pixels {
        out.extend_from_slice(&p[..3]);
    }
    std::fs::write(path, out).unwrap();
}

#[test]
#[ignore = "von Hand: legt Bilder unter captures/s4/ ab"]
fn snapshot() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("captures/s4");
    std::fs::create_dir_all(&out).unwrap();
    let g = Headless::new().expect("Grafikadapter");
    let mut files: Vec<_> = std::fs::read_dir(root.join("fixtures/real"))
        .map(|d| d.map(|e| e.unwrap().path()).collect())
        .unwrap_or_default();
    files.sort();
    for path in files
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
    {
        let chart = Chart::load(path).unwrap();
        let axes = Axes::new(&chart, kw_render::metrics());
        let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
        let (min_w, min_h) = axes.min_window;
        let narrow = ((min_w * 1.5).ceil() as u32, (min_h * 1.5).ceil() as u32);
        for (w, h, scale, tag) in [
            (2400u32, 1400u32, 2.0f64, "mac"),
            (1800, 1050, 1.5, "win"),
            (narrow.0, narrow.1, 1.5, "schmal"),
        ] {
            let layout = axes.layout(w, h, scale);
            let mut nav = Navigator::new(chart.min_tick);
            nav.layout(&chart.bars, layout.plot, scale);
            if tag == "schmal" {
                for _ in 0..8 {
                    nav.input(&chart.bars, Input::Pinch(-1.0));
                }
            }
            let view = nav.layout(&chart.bars, layout.plot, scale);
            let cursor = (
                f64::from(layout.plot.width) * 0.6,
                f64::from(layout.plot.height) * 0.4,
            );
            for (name, cur) in [("leer", None), ("kreuz", Some(cursor))] {
                let scene = chart_scene(&chart.bars, &view, &layout, axes.decor(), cur);
                let mut r = Renderer::new(&g.device, &g.queue, TARGET_FORMAT, Palette::default());
                r.prepare(&g.device, &g.queue, w, h, scale, &scene).unwrap();
                let target = Offscreen::new(&g.device, w, h, TARGET_FORMAT);
                let mut encoder = g
                    .device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
                r.render(&mut encoder, target.view()).unwrap();
                let image = target.read(&g.device, &g.queue, encoder).unwrap();
                write_ppm(&out.join(format!("{stem}-{tag}-{name}.ppm")), &image);
            }
        }
    }
}

/// Preislinien (Funktion „Optionen im Chart“) auf der künstlichen Reihe:
/// `cargo test -p kerzen-watch -- --ignored snapshot_lines` legt Bilder
/// unter `captures/optionen/` ab. Keine echten Positionen.
#[test]
#[ignore = "von Hand: legt Bilder unter captures/optionen/ ab"]
fn snapshot_lines() {
    use kw_core::{Decor, LineKind, PriceLine};
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("captures/optionen");
    std::fs::create_dir_all(&out).unwrap();
    let g = Headless::new().expect("Grafikadapter");
    let chart = Chart::synthetic();
    let axes = Axes::new(&chart, kw_render::metrics());
    let (w, h, scale) = (2400u32, 1400u32, 2.0f64);
    let layout = axes.layout(w, h, scale);
    let mut nav = Navigator::new(chart.min_tick);
    let view = nav.layout(&chart.bars, layout.plot, scale);
    let (lo, hi) = (
        view.y_to_price(f64::from(layout.plot.height)),
        view.y_to_price(0.0),
    );
    let at = |t: f64| lo + (hi - lo) * t;
    let line = |price: f64, kind, text: &str, dashed| PriceLine {
        price,
        kind,
        text: text.into(),
        dashed,
    };
    let lines = [
        line(
            at(0.3),
            LineKind::ShortPut,
            "-2 P 540 · 19.12. · 17 T · -4.2%",
            false,
        ),
        line(at(0.24), LineKind::ShortPut, "BE P 540 · -4.6%", true),
        line(
            at(0.31),
            LineKind::ShortPut,
            "-1 P 541 · 16.01.27 · 45 T · -4.0%",
            false,
        ),
        line(at(0.7), LineKind::Manual, "", false),
        line(at(0.55), LineKind::Entry, "+100 @ 551.20", false),
        line(
            at(0.85),
            LineKind::LongOption,
            "+1 C 600 · 19.12. · 17 T · +6.4%",
            false,
        ),
        line(
            hi * 1.5,
            LineKind::ShortCall,
            "-1 C 700 · 16.01.27 · 45 T · +24.2%",
            false,
        ),
        line(
            lo * 0.5,
            LineKind::LongOption,
            "+1 P 400 · 20.03.27 · 108 T · -29.0%",
            false,
        ),
    ];
    let decor = Decor {
        lines: &lines,
        ..axes.decor()
    };
    let cursor = (
        f64::from(layout.plot.width) * 0.5,
        view.price_to_y(at(0.3)) + 2.0,
    );
    for (name, cur) in [("leer", None), ("kreuz", Some(cursor))] {
        let scene = chart_scene(&chart.bars, &view, &layout, decor, cur);
        let mut r = Renderer::new(&g.device, &g.queue, TARGET_FORMAT, Palette::default());
        r.prepare(&g.device, &g.queue, w, h, scale, &scene).unwrap();
        let target = Offscreen::new(&g.device, w, h, TARGET_FORMAT);
        let mut encoder = g
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        r.render(&mut encoder, target.view()).unwrap();
        let image = target.read(&g.device, &g.queue, encoder).unwrap();
        write_ppm(&out.join(format!("linien-{name}.ppm")), &image);
    }
}

/// Leiste mit Gruppen und Gruppe „Depot“ und mehrzeiliger Zustand der
/// Tickersuche (Paket 2 „Ticker und Watchlist“) auf der künstlichen Reihe:
/// `cargo test -p kerzen-watch -- --ignored --nocapture snapshot_watchlist`
/// legt Bilder unter `captures/watchlist/` ab. Zusammengesetzt wie in
/// `App::redraw`: Chart neben der Leiste, Kerzengrößen oben links, Leiste
/// rechts. Erfundene Symbole und Kurse, keine Positionen.
#[test]
#[ignore = "von Hand: legt Bilder unter captures/watchlist/ ab"]
fn snapshot_watchlist() {
    use kw_core::{
        BarSize, Decor, Direction, SidebarEntry, SidebarHeader, SidebarLayout, SidebarRow,
        ToolbarLayout, sidebar_scene, sidebar_width_logical, toolbar_scene,
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("captures/watchlist");
    std::fs::create_dir_all(&out).unwrap();
    let g = Headless::new().expect("Grafikadapter");
    let chart = Chart::synthetic();
    let axes = Axes::new(&chart, kw_render::metrics());

    let header = |title: &str, count, collapsed, active| {
        SidebarEntry::Header(SidebarHeader {
            title: title.into(),
            count,
            collapsed,
            active,
        })
    };
    let row = |symbol: &str, price: &str, change: &str, direction| SidebarRow {
        symbol: symbol.into(),
        price: price.into(),
        change: change.into(),
        direction,
        current: false,
        stale: false,
        held: false,
    };
    let entries = vec![
        // Gruppe „Depot“: Tagesänderung wie überall, nie aktiv, kein
        // Punkt; Futures mit Monat.
        header("Depot", 4, false, false),
        SidebarEntry::Row(row("ABCD", "101.25", "-3.02%", Direction::Down)),
        SidebarEntry::Row(row("EFGZ6", "2405.50", "+0.12%", Direction::Up)),
        SidebarEntry::Row(row("HIJ", "48.07", "+1.25%", Direction::Up)),
        SidebarEntry::Row(SidebarRow {
            stale: true,
            ..row("KLMN@ARCA", "6012.25", "+0.98%", Direction::Up)
        }),
        // Aktive Gruppe mit dem Chart des Fensters.
        header("Indizes", 5, false, true),
        SidebarEntry::Row(SidebarRow {
            current: true,
            ..row("OPQ", "17.85", "-2.10%", Direction::Down)
        }),
        SidebarEntry::Row(SidebarRow {
            held: true,
            ..row("RST", "598.12", "+0.41%", Direction::Up)
        }),
        SidebarEntry::Row(SidebarRow {
            stale: true,
            ..row("UVW", "3201.4", "-0.35%", Direction::Down)
        }),
        SidebarEntry::Row(SidebarRow {
            held: true,
            stale: true,
            ..row("XYZ", "75.30", "0.00%", Direction::Flat)
        }),
        SidebarEntry::Row(row("WART", "...", "", Direction::Flat)),
        header("Futures", 4, true, false),
        header("Eine sehr lange Gruppe mit Namen", 12, false, false),
        SidebarEntry::Row(row("LANGSYMBOL@NYSE", "12345.75", "+12.34%", Direction::Up)),
        SidebarEntry::Row(row("ZZ", "1.0025", "-0.01%", Direction::Down)),
    ];
    let status = "Eingabe: AAP\n\
                  > AAPL     STK NASDAQ   APPLE INC\n  \
                  AAP      STK NYSE     ADVANCE AUTO PARTS";
    let (min_w, min_h) = axes.min_window;
    // Größen logisch, physisch mal Skalierung; „geblättert“ zeigt die
    // letzte Zeile (Auswahl mit ↓), „mini“ ist etwa die kleinste Breite,
    // bei der die App die Leiste noch zeigt.
    let last = Some(entries.len() - 1);
    let mini_w = (min_w + sidebar_width_logical(axes.metrics)).ceil();
    let sizes = [
        (1200.0, 700.0, 2.0, "gross-2x", None),
        (1200.0, 700.0, 1.0, "gross-1x", None),
        (700.0, 300.0, 2.0, "klein-2x", None),
        (700.0, 300.0, 2.0, "klein-2x-geblaettert", last),
        (mini_w, min_h.ceil(), 2.0, "mini-2x", None),
    ];
    for (lw, lh, scale, tag, reveal) in sizes {
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let sidebar = SidebarLayout::new(w, h, scale, axes.metrics).expect("Leiste passt");
        let shown_by_app = f64::from(sidebar.chart_width()) / scale + 0.5 >= min_w;
        let chart_w = sidebar.chart_width();
        let layout = axes.layout(chart_w, h, scale);
        assert!(layout.plot.is_drawable(), "{tag}");
        let toolbar =
            ToolbarLayout::new(layout.plot.width, layout.plot.height, scale, axes.metrics);
        let first = sidebar.first_row(entries.len(), 0, reveal);
        let status_w = status
            .lines()
            .map(|r| axes.metrics.box_width(r, scale) + 2 * layout.pad_x)
            .max()
            .unwrap_or(0);
        println!(
            "{tag}: {w}×{h} physisch, Mindestgröße {min_w:.0}×{min_h:.0} logisch, \
             Leiste in der App {}, Kerzengrößen {}, {} von {} Einträgen ab {first}, \
             Fläche {} breit, Zustand {} breit (physisch)",
            if shown_by_app { "ja" } else { "nein" },
            if toolbar.is_some() { "ja" } else { "nein" },
            sidebar.visible_rows(entries.len() - first),
            entries.len(),
            layout.plot.width,
            status_w,
        );
        let mut nav = Navigator::new(chart.min_tick);
        let view = nav.layout(&chart.bars, layout.plot, scale);
        let cursor = (
            f64::from(layout.plot.width) * 0.45,
            f64::from(layout.plot.height) * 0.55,
        );
        // Maus im Kasten des Zustands, wenn er neben den Werten Platz hat.
        let top = toolbar.map_or(0, |t| t.height) as f64;
        let in_status = (
            f64::from(layout.plot.width) - 60.0 * scale,
            top + 20.0 * scale,
        );
        let with_cursor = lw + 0.5 >= min_w && lh + 0.5 >= min_h;
        let mut variants = vec![("leer", None)];
        if with_cursor {
            variants.push(("kreuz", Some(cursor)));
            variants.push(("kreuz-zustand", Some(in_status)));
        }
        for (name, cur) in variants {
            let decor = Decor {
                status: Some(status),
                top: toolbar.map_or(0, |t| t.height),
                ..axes.decor()
            };
            let mut scene = chart_scene(&chart.bars, &view, &layout, decor, cur);
            if let Some(t) = toolbar {
                toolbar_scene(&t, BarSize::M5, &mut scene);
            }
            sidebar_scene(
                &sidebar,
                crate::watchlist::TITLE,
                &entries,
                first,
                Some(crate::watchlist::HINT),
                &mut scene,
            );
            kw_core::menu_mark_scene(&sidebar, false, &mut scene);
            let mut r = Renderer::new(&g.device, &g.queue, TARGET_FORMAT, Palette::default());
            r.prepare(&g.device, &g.queue, w, h, scale, &scene).unwrap();
            let target = Offscreen::new(&g.device, w, h, TARGET_FORMAT);
            let mut encoder = g
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
            r.render(&mut encoder, target.view()).unwrap();
            let image = target.read(&g.device, &g.queue, encoder).unwrap();
            write_ppm(&out.join(format!("watchlist-{tag}-{name}.ppm")), &image);
        }
    }
}

/// Zeichnet `scene` offscreen in `w × h` physischen Pixeln und schreibt
/// das Bild nach `path`.
pub(crate) fn render_ppm(
    g: &Headless,
    (w, h, scale): (u32, u32, f64),
    palette: Palette,
    scene: &kw_core::Scene,
    path: &Path,
) {
    let mut r = Renderer::new(&g.device, &g.queue, TARGET_FORMAT, palette);
    r.prepare(&g.device, &g.queue, w, h, scale, scene).unwrap();
    let target = Offscreen::new(&g.device, w, h, TARGET_FORMAT);
    let mut encoder = g
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    r.render(&mut encoder, target.view()).unwrap();
    let image = target.read(&g.device, &g.queue, encoder).unwrap();
    write_ppm(path, &image);
}

/// Raster (Paket 3): mehrere Charts in einem Fenster, zusammengesetzt wie
/// in `ChartWindow::redraw`: Fläche neben der Watchlist, Zellen aus
/// `raster::cells`, Szenen aus `pane::compose`, darüber die Leiste rechts.
/// `cargo test -p kerzen-watch -- --ignored --nocapture snapshot_raster`
/// legt Bilder unter `captures/raster/` ab und meldet Teile einer Zelle,
/// die über sie hinausreichen. Nur Reihen aus der künstlichen
/// (`Chart::synthetic`), umgerechnet auf andere Preise und Kerzengrößen;
/// erfundene Symbole, keine Positionen.
#[test]
#[ignore = "von Hand: legt Bilder unter captures/raster/ ab"]
fn snapshot_raster() {
    use kw_core::chart::MIN_WINDOW_LOGICAL;
    use kw_core::raster::{self, Grid};
    use kw_core::{
        Bar, BarSize, Direction, LineKind, PlotRect, PriceLine, RasterField, SidebarEntry,
        SidebarHeader, SidebarLayout, SidebarRow, ToolbarLayout, sidebar_scene,
        sidebar_width_logical,
    };
    use kw_ib::live::Status;

    use crate::pane::{self, Extras, Pane};

    /// Wie `SEP_LOGICAL` in `app.rs`: Trennlinie in der Mindestgröße.
    const SEP_LOGICAL: f64 = 2.0;

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("captures/raster");
    std::fs::create_dir_all(&out).unwrap();
    let g = Headless::new().expect("Grafikadapter");
    let metrics = kw_render::metrics();
    let base = Chart::synthetic();

    // Reihe `kind` aus den letzten Kerzen der künstlichen: Preise mal
    // `factor` auf den Tick gerundet, Abstand der Kerzengröße.
    let series = |kind: usize| -> Chart {
        let (factor, tick, size, zone, name) = [
            (1.0, 0.25, BarSize::M1, "US/Central", "AAAZ6"),
            (0.01, 0.01, BarSize::M5, "US/Eastern", "BBBB"),
            (5.0, 0.25, BarSize::H1, "US/Eastern", "CCCZ6"),
            (0.001, 0.0001, BarSize::M15, "US/Eastern", "DDDD"),
            (0.25, 0.05, BarSize::M30, "US/Central", "EEEE"),
            // Anleihe-Future mit Tick 1/64: Zweiunddreißigstel
            // (Paket „ZN-Preisformat“).
            (0.04, 1.0 / 64.0, BarSize::M15, "US/Central", "FFFZ6"),
        ][kind % 6];
        // Durch die Ticks je Einheit teilen statt mit dem Tick malnehmen:
        // So ist jeder Preis die nächste Zahl zu seinem Dezimaltext, wie
        // beim Lesen einer Antwort der TWS.
        let per_unit = (1.0_f64 / tick).round();
        let snap = |p: f64| (p * factor * per_unit).round() / per_unit;
        let n = 3000;
        let bars = base.bars[base.bars.len() - n..]
            .iter()
            .enumerate()
            .map(|(i, b)| Bar {
                // Ab Mitternacht UTC, damit jede Kerzengröße auf runden
                // Zeiten liegt.
                time: 1_699_920_000 + size.seconds() * i as i64,
                open: snap(b.open),
                high: snap(b.high),
                low: snap(b.low),
                close: snap(b.close),
                volume: 0.0,
            })
            .collect();
        Chart {
            title: format!("kerzen-watch – {name} {}", size.label()),
            bars,
            min_tick: tick,
            time_zone: kw_core::tz::exchange_zone(zone).unwrap(),
            bar_size: size,
            kind: kw_core::InstrumentKind::Stock,
        }
    };
    let empty = |size: BarSize| Chart {
        title: "kerzen-watch – leer".into(),
        bars: Vec::new(),
        min_tick: 0.01,
        time_zone: kw_core::tz::exchange_zone("US/Eastern").unwrap(),
        bar_size: size,
        kind: kw_core::InstrumentKind::Stock,
    };

    let header = |title: &str, count, active| {
        SidebarEntry::Header(SidebarHeader {
            title: title.into(),
            count,
            collapsed: false,
            active,
        })
    };
    let row = |symbol: &str, price: &str, change: &str, direction, current| {
        SidebarEntry::Row(SidebarRow {
            symbol: symbol.into(),
            price: price.into(),
            change: change.into(),
            direction,
            current,
            stale: false,
            held: false,
        })
    };

    /// Ein Fall: Name, logische Größe (`None`: genau die Mindestgröße mit
    /// Leiste), Skalierung, Raster, aktive Zelle, Vorwahlen offen,
    /// Fadenkreuz (Zelle und Ort als Anteil der Fläche), leere Zellen mit
    /// Zustand, Zelle mit Zustand über Kerzen, Zelle mit Preislinien, ob
    /// in der aktiven Zelle getippt wird (Eingabe mit Treffern der Suche).
    struct Case {
        tag: &'static str,
        size: Option<(f64, f64)>,
        scale: f64,
        grid: Grid,
        active: usize,
        open: bool,
        cross: (usize, f64, f64),
        empty: &'static [(usize, Option<Status>)],
        stale: Option<usize>,
        lines: Option<usize>,
        typing: bool,
    }
    let grid = |c, r| Grid::new(c, r).unwrap();
    let cases = [
        Case {
            tag: "2x2-2x",
            size: Some((1600.0, 900.0)),
            scale: 2.0,
            grid: grid(2, 2),
            active: 1,
            open: false,
            cross: (2, 0.93, 0.9),
            empty: &[(3, Some(Status::Loading))],
            stale: Some(1),
            lines: Some(0),
            typing: false,
        },
        Case {
            tag: "4x4-2x",
            size: Some((1440.0, 900.0)),
            scale: 2.0,
            grid: grid(4, 4),
            active: 6,
            open: false,
            cross: (9, 0.9, 0.85),
            empty: &[(5, Some(Status::Disconnected { retry_in: 5 })), (14, None)],
            stale: Some(7),
            lines: Some(10),
            typing: false,
        },
        Case {
            tag: "4x4-min-2x",
            size: None,
            scale: 2.0,
            grid: grid(4, 4),
            active: 15,
            open: false,
            cross: (9, 0.9, 0.85),
            empty: &[
                (5, Some(Status::Disconnected { retry_in: 5 })),
                (14, Some(Status::CompetingSession { retry_in: 10 })),
            ],
            stale: Some(7),
            lines: Some(10),
            typing: true,
        },
        Case {
            tag: "3x2-1x",
            size: Some((1280.0, 800.0)),
            scale: 1.0,
            grid: grid(3, 2),
            active: 0,
            open: false,
            cross: (5, 0.6, 0.45),
            empty: &[(1, Some(Status::NoData))],
            stale: Some(3),
            lines: Some(5),
            typing: false,
        },
        Case {
            tag: "1x1-2x",
            size: Some((1200.0, 700.0)),
            scale: 2.0,
            grid: Grid::ONE,
            active: 0,
            open: false,
            cross: (0, 0.6, 0.4),
            empty: &[],
            stale: None,
            lines: Some(0),
            typing: false,
        },
        Case {
            tag: "2x2-offen-1.5x",
            size: Some((1400.0, 850.0)),
            scale: 1.5,
            grid: grid(2, 2),
            active: 0,
            open: true,
            cross: (3, 0.5, 0.5),
            empty: &[(2, Some(Status::Loading))],
            stale: None,
            lines: None,
            typing: false,
        },
    ];

    for case in &cases {
        let scale = case.scale;
        let n = case.grid.count();
        let mut panes: Vec<Pane> = (0..n)
            .map(|i| {
                let chart = match case.empty.iter().find(|(c, _)| *c == i) {
                    Some(_) => empty(BarSize::M5),
                    None => series(i),
                };
                let mut p = Pane::new(i as u64, chart, None, metrics);
                p.raster = case.grid != Grid::ONE;
                p
            })
            .collect();

        // Mindestgröße wie `ChartWindow::min_size`.
        let (min_w, min_h) = if case.grid == Grid::ONE {
            panes[0].axes.min_window
        } else {
            let (mut w, mut h) = (0.0_f64, 0.0_f64);
            for p in &panes {
                w = w.max(p.axes.min_cell.0);
                h = h.max(p.axes.min_cell.1);
            }
            let (cols, rows) = (f64::from(case.grid.cols), f64::from(case.grid.rows));
            (
                (cols * w + (cols - 1.0) * SEP_LOGICAL).max(MIN_WINDOW_LOGICAL.0),
                (rows * h + (rows - 1.0) * SEP_LOGICAL).max(MIN_WINDOW_LOGICAL.1),
            )
        };
        let list_w = sidebar_width_logical(metrics);
        let (lw, lh) = case.size.unwrap_or(((min_w + list_w).ceil(), min_h.ceil()));
        let (w, h) = ((lw * scale).round() as u32, (lh * scale).round() as u32);

        // Leiste und Fläche wie `ChartWindow::sidebar` und `area`.
        let sidebar = SidebarLayout::new(w, h, scale, metrics)
            .filter(|l| f64::from(l.chart_width()) / scale + 0.5 >= min_w);
        let area = PlotRect {
            x0: 0,
            y0: 0,
            width: sidebar.map_or(w, |l| l.chart_width().min(w)),
            height: h,
        };
        let cells = raster::cells(area, case.grid, raster::separator_px(scale));
        assert_eq!(cells.len(), n, "{}", case.tag);

        // Fadenkreuz in Koordinaten seiner Zelle.
        let (ci, fx, fy) = case.cross;
        let plot = panes[ci].plot(cells[ci], scale).expect("Fläche");
        let at = (f64::from(plot.width) * fx, f64::from(plot.height) * fy);
        panes[ci].input(
            kw_core::Input::CursorMoved { x: at.0, y: at.1 },
            cells[ci],
            scale,
        );

        let mut fallback = false;
        let extras: Vec<Extras> = cells
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let p = &mut panes[i];
                // Wie `ChartWindow::toolbar` und `Pane::toolbar` für einen
                // Live-Chart, der wechseln kann.
                let _toolbar = p.plot(*c, scale).and_then(|plot| {
                    let plain = || ToolbarLayout::new(plot.width, plot.height, scale, metrics);
                    if i == 0 {
                        let field = RasterField {
                            grid: case.grid,
                            open: case.open,
                            sync: true,
                        };
                        ToolbarLayout::with_raster(plot.width, plot.height, scale, metrics, field)
                            .or_else(|| {
                                fallback = true;
                                plain()
                            })
                    } else {
                        plain()
                    }
                });
                // Wie `ChartWindow::redraw`: die Eingabe in der aktiven
                // Zelle, sonst der Zustand der Verbindung.
                let typed = (case.typing && i == case.active).then(|| {
                    "Eingabe: ABC\n\
                     > ABCD      STK NASDAQ   ABC HOLDINGS INC\n  \
                     ABCE      STK NYSE     ABC ENERGY CORP"
                        .to_owned()
                });
                let status = typed.or_else(|| {
                    case.empty
                        .iter()
                        .find(|(e, _)| *e == i)
                        .and_then(|(_, s)| s.as_ref().map(Status::text))
                        .or_else(|| (case.stale == Some(i)).then(|| Status::Stale.text()))
                });
                let lines = match (case.lines == Some(i), p.view(*c, scale)) {
                    (true, Some(view)) => {
                        let (lo, hi) = (
                            view.y_to_price(f64::from(view.plot.height)),
                            view.y_to_price(0.0),
                        );
                        let at = |t: f64| lo + (hi - lo) * t;
                        vec![
                            PriceLine {
                                price: at(0.3),
                                kind: LineKind::ShortPut,
                                text: "-2 P 540 · 19.12. · 17 T · -4.2%".into(),
                                dashed: false,
                            },
                            PriceLine {
                                price: at(0.2),
                                kind: LineKind::ShortPut,
                                text: "BE P 540 · -6.1%".into(),
                                dashed: true,
                            },
                            PriceLine {
                                price: at(1.4),
                                kind: LineKind::LongOption,
                                text: "+1 C 600 · 16.01.27 · 45 T · +9.0%".into(),
                                dashed: false,
                            },
                            PriceLine {
                                price: at(0.7),
                                kind: LineKind::Manual,
                                text: String::new(),
                                dashed: false,
                            },
                        ]
                    }
                    _ => Vec::new(),
                };
                // Wie `ChartWindow::redraw`: im Raster Name und schlichte
                // Linien.
                let several = cells.len() > 1;
                let mut lines = lines;
                if several {
                    kw_core::plain_lines(&mut lines);
                }
                Extras {
                    status,
                    lines,
                    name: several.then(|| format!("TEST{i}")),
                    drawings: None,
                    auto_hover: false,
                    ..Extras::default()
                }
            })
            .collect();

        // Jede Zelle für sich: Was über ihren Rand reicht, steht im Protokoll.
        for (i, (p, c)) in panes.iter_mut().zip(&cells).enumerate() {
            let e = &extras[i];
            let (part, _) = p.scene(
                *c,
                scale,
                e.status.as_deref(),
                &e.lines,
                e.name.as_deref(),
                None,
                e.auto_hover,
            );
            let (cw, ch) = (i64::from(c.width), i64::from(c.height));
            let outside =
                |x: i64, y: i64, ww: i64, hh: i64| x < 0 || y < 0 || x + ww > cw || y + hh > ch;
            let mut bad = Vec::new();
            for o in part.underlays.iter().chain(&part.overlays) {
                if outside(o.x.into(), o.y.into(), o.w.into(), o.h.into()) {
                    bad.push(format!(
                        "Rechteck {:?} {},{} {}×{}",
                        o.ink, o.x, o.y, o.w, o.h
                    ));
                }
            }
            for r in &part.rects {
                if outside(r.x.into(), r.y.into(), r.w.into(), r.h.into()) {
                    bad.push(format!("Kerze {},{} {}×{}", r.x, r.y, r.w, r.h));
                }
            }
            for l in &part.labels {
                let k = l.clip;
                if outside(k.x0.into(), k.y0.into(), k.width.into(), k.height.into()) {
                    bad.push(format!("Text {:?} Ausschnitt {k:?}", l.text));
                }
            }
            for t in &part.hints {
                let k = t.clip;
                if outside(k.x0.into(), k.y0.into(), k.width.into(), k.height.into()) {
                    bad.push(format!("Hinweis {:?} Ausschnitt {k:?}", t.text));
                }
            }
            for b in &bad {
                println!("{} Zelle {i}: über den Rand: {b}", case.tag);
            }
        }

        let (mut scene, crosses) =
            pane::compose(&mut panes, &cells, area, case.active, scale, &extras);
        if let Some(l) = sidebar {
            let symbols = ["AAAZ6", "BBBB", "CCCZ6", "DDDD", "EEEE"];
            let shown = symbols[case.active % 5];
            let mut entries = vec![header("Watchlist", symbols.len(), true)];
            for (k, s) in symbols.iter().enumerate() {
                let (change, dir) = if k % 2 == 0 {
                    ("+0.42%", Direction::Up)
                } else {
                    ("-1.10%", Direction::Down)
                };
                entries.push(row(s, "123.45", change, dir, *s == shown));
            }
            let first = l.first_row(entries.len(), 0, None);
            sidebar_scene(
                &l,
                crate::watchlist::TITLE,
                &entries,
                first,
                Some(crate::watchlist::HINT),
                &mut scene,
            );
            kw_core::menu_mark_scene(&l, false, &mut scene);
        }
        let _ = (
            fallback,
            toolbar_note(&case.grid, &panes, cells[0], scale, metrics),
        );
        println!(
            "{}: {w}×{h} physisch ({lw}×{lh} logisch, Skalierung {scale}), Mindestgröße \
             {min_w:.0}×{min_h:.0} logisch, Watchlist {}, Zelle 0 {}×{} physisch \
             ({:.0}×{:.0} logisch), Fadenkreuz in Zelle {ci}: {}",
            case.tag,
            if sidebar.is_some() { "ja" } else { "nein" },
            cells[0].width,
            cells[0].height,
            f64::from(cells[0].width) / scale,
            f64::from(cells[0].height) / scale,
            if crosses[ci].is_some() { "ja" } else { "nein" },
        );
        render_ppm(
            &g,
            (w, h, scale),
            Palette::default(),
            &scene,
            &out.join(format!("raster-{}.ppm", case.tag)),
        );
        // Einstellungen: derselbe Fall in Schwarz mit offenem Menü und
        // hellem Feld im Kopf der Watchlist.
        if case.tag == "2x2-2x" || case.tag == "4x4-min-2x" {
            let black = kw_core::Settings {
                theme: kw_core::Theme::Black,
                ..kw_core::Settings::default()
            };
            if let Some(l) = sidebar {
                scene
                    .labels
                    .retain(|t| t.text != kw_core::settings::MENU_MARK);
                kw_core::menu_mark_scene(&l, true, &mut scene);
            }
            let menu =
                kw_core::SettingsLayout::new(w, h, scale, metrics, &black).expect("Menü passt");
            kw_core::settings_scene(&menu, &mut scene);
            render_ppm(
                &g,
                (w, h, scale),
                Palette::of_theme(black.theme),
                &scene,
                &out.join(format!("raster-{}-schwarz-menue.ppm", case.tag)),
            );
        }
    }
}

fn toolbar_note(
    grid: &kw_core::raster::Grid,
    panes: &[crate::pane::Pane],
    c0: kw_core::PlotRect,
    scale: f64,
    metrics: kw_core::TextMetrics,
) -> f64 {
    let field = kw_core::RasterField {
        grid: *grid,
        open: false,
        sync: true,
    };
    let _ = panes[0].plot(c0, scale);
    kw_core::ToolbarLayout::with_raster(100_000, 100_000, scale, metrics, field)
        .map_or(0.0, |l| l.width() as f64 / scale)
}

/// Neues Layout (Kopfleiste, Werkzeugleiste links, Watchlist rechts) samt allen
/// Zeichentools, Kontextleiste, Layout-Popover, Such-Dropdown und Tooltip in
/// Standard- und OLED-Schwarz-Palette sowie schmalem Fenster:
/// `cargo test -p kerzen-watch -- --ignored --nocapture snapshot_layout_drawings`
/// legt PPM-Bilder unter `captures/layout_drawings/` ab (nur künstliche Daten).
#[test]
#[ignore = "von Hand: legt Bilder unter captures/layout_drawings/ ab"]
fn snapshot_layout_drawings() {
    use kw_core::raster::{self, Grid};
    use kw_core::{
        BarSize, Direction, DrawAnchor, DrawTool, Drawing, DrawingBarHit, DrawingBarLayout,
        DrawingColor, DrawingShape, GridSync, LayoutPopoverHit, LayoutPopoverLayout, LineStyle,
        MeasureOverlay, PlotRect, RailHit, RailState, SearchDropdownLayout, SidebarEntry,
        SidebarHeader, SidebarLayout, SidebarRow, StrokeWidth, Theme, ToolRailLayout, TooltipSide,
        TopBarHit, TopBarLayout, TopBarState, add_mark_scene, drawing_bar_scene,
        layout_popover_scene, search_dropdown_scene, sidebar_scene_hover, toolrail_scene,
        tooltip_scene, topbar_scene,
    };

    use crate::pane::{self, Extras, Pane, PaneDrawings};

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("captures/layout_drawings");
    std::fs::create_dir_all(&out).unwrap();
    let g = Headless::new().expect("Grafikadapter");
    let metrics = kw_render::metrics();
    let base = Chart::synthetic();

    let entries = vec![
        SidebarEntry::Header(SidebarHeader {
            title: "Indizes".into(),
            count: 4,
            collapsed: false,
            active: true,
        }),
        SidebarEntry::Row(SidebarRow {
            symbol: "DEMO".into(),
            price: format!("{:.2}", base.bars.last().unwrap().close),
            change: "+0.84%".into(),
            direction: Direction::Up,
            current: true,
            stale: false,
            held: true,
        }),
        SidebarEntry::Row(SidebarRow {
            symbol: "ALFA".into(),
            price: "214.50".into(),
            change: "-0.42%".into(),
            direction: Direction::Down,
            current: false,
            stale: false,
            held: false,
        }),
        SidebarEntry::Row(SidebarRow {
            symbol: "BETA".into(),
            price: "1892.0".into(),
            change: "+1.15%".into(),
            direction: Direction::Up,
            current: false,
            stale: false,
            held: false,
        }),
        SidebarEntry::Row(SidebarRow {
            symbol: "GAMA".into(),
            price: "48.10".into(),
            change: "0.00%".into(),
            direction: Direction::Flat,
            current: false,
            stale: true,
            held: false,
        }),
    ];

    // Zeichnungen aus dem sichtbaren rechten Bereich der künstlichen Reihe.
    let n = base.bars.len();
    let bar = |back: usize| base.bars[n.saturating_sub(back)];
    let sample_drawings = vec![
        Drawing {
            id: 1,
            shape: DrawingShape::Trendline {
                a: DrawAnchor {
                    time: bar(110).time,
                    price: bar(110).low,
                },
                b: DrawAnchor {
                    time: bar(45).time,
                    price: bar(45).high,
                },
            },
            color: DrawingColor::Blue,
            style: LineStyle::Solid,
            width: StrokeWidth::Medium,
        },
        Drawing {
            id: 2,
            shape: DrawingShape::Ray {
                a: DrawAnchor {
                    time: bar(95).time,
                    price: bar(95).high,
                },
                b: DrawAnchor {
                    time: bar(60).time,
                    price: bar(60).high,
                },
            },
            color: DrawingColor::Amber,
            style: LineStyle::Dashed,
            width: StrokeWidth::Thin,
        },
        Drawing {
            id: 3,
            shape: DrawingShape::HorizontalLine {
                price: bar(30).close,
            },
            color: DrawingColor::Teal,
            style: LineStyle::Solid,
            width: StrokeWidth::Thin,
        },
        Drawing {
            id: 4,
            shape: DrawingShape::VerticalLine { time: bar(75).time },
            color: DrawingColor::Violet,
            style: LineStyle::Dashed,
            width: StrokeWidth::Thin,
        },
        Drawing {
            id: 5,
            shape: DrawingShape::Rectangle {
                a: DrawAnchor {
                    time: bar(130).time,
                    price: bar(130).low,
                },
                b: DrawAnchor {
                    time: bar(98).time,
                    price: bar(115).high,
                },
            },
            color: DrawingColor::Teal,
            style: LineStyle::Solid,
            width: StrokeWidth::Thin,
        },
        Drawing {
            id: 6,
            shape: DrawingShape::Channel {
                a: DrawAnchor {
                    time: bar(85).time,
                    price: bar(85).low,
                },
                b: DrawAnchor {
                    time: bar(25).time,
                    price: bar(25).low,
                },
                price_offset: (bar(55).high - bar(55).low).max(2.0) * 1.6,
            },
            color: DrawingColor::Violet,
            style: LineStyle::Solid,
            width: StrokeWidth::Thin,
        },
        Drawing {
            id: 7,
            shape: DrawingShape::FibRetracement {
                a: DrawAnchor {
                    time: bar(100).time,
                    price: bar(100).high,
                },
                b: DrawAnchor {
                    time: bar(56).time,
                    price: bar(56).low,
                },
            },
            color: DrawingColor::Amber,
            style: LineStyle::Solid,
            width: StrokeWidth::Thin,
        },
    ];
    let sample_measure = MeasureOverlay {
        a: DrawAnchor {
            time: bar(125).time,
            price: bar(125).close,
        },
        b: DrawAnchor {
            time: bar(102).time,
            price: bar(102).high,
        },
    };

    // --- 1) 1×1 Standard & OLED-Schwarz mit allen Zeichentools, Kontextleiste und Tooltip ---
    for (tag, theme) in [
        ("1x1-standard", Theme::Standard),
        ("1x1-oled-black", Theme::Black),
    ] {
        let (lw, lh, scale) = (1360.0, 800.0, 2.0);
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let top_state = TopBarState {
            symbol: "DEMO",
            search_text: None,
            search_invalid: false,
            bar_size: Some(BarSize::M5),
            extended_hours: false,
            grid: Grid::ONE,
            layout_open: false,
            same_size: false,
            list_open: true,
            settings_open: false,
            can_switch: true,
            indicators_open: false,
            chart_style: kw_core::ChartStyle::Candles,
            chart_style_open: false,
            continuous: None,
        };
        let topbar = TopBarLayout::new(w, h, scale, metrics, &top_state).unwrap();
        let toolrail = ToolRailLayout::new(w, h, topbar.height, scale).unwrap();
        let sidebar = SidebarLayout::with_top(w, h, topbar.height, scale, metrics).unwrap();
        let area = PlotRect {
            x0: toolrail.width as i32,
            y0: topbar.height as i32,
            width: sidebar.chart_width() - toolrail.width as u32,
            height: h - topbar.height as u32,
        };
        let cells = raster::cells(area, Grid::ONE, raster::separator_px(scale));
        let mut panes = vec![Pane::new(1, base.clone(), None, metrics)];
        let extras = vec![Extras {
            status: None,
            lines: Vec::new(),
            name: Some("DEMO · 5m".into()),
            drawings: Some(PaneDrawings {
                bar_seconds: base.bar_size.seconds(),
                weekend: None,
                drawings: sample_drawings.clone(),
                draft: None,
                selected: Some(1),
                hovered: None,
                measure: Some(sample_measure),
                magnet_snap: None,
                hidden: false,
            }),
            auto_hover: false,
            ..Extras::default()
        }];
        let (mut scene, _) = pane::compose(&mut panes, &cells, area, 0, scale, &extras);
        topbar_scene(
            &topbar,
            &top_state,
            Some(TopBarHit::LayoutToggle),
            &mut scene,
        );
        let rail_state = RailState {
            active: DrawTool::Crosshair,
            magnet: true,
            stay_in_tool: false,
            hidden: false,
            has_selection: true,
            has_drawings: true,
        };
        toolrail_scene(
            &toolrail,
            rail_state,
            Some(RailHit::Tool(DrawTool::Trendline)),
            &mut scene,
        );
        sidebar_scene_hover(
            &sidebar,
            crate::watchlist::TITLE,
            &entries,
            0,
            Some(crate::watchlist::HINT),
            Some(2),
            &mut scene,
        );
        add_mark_scene(&sidebar, false, &mut scene);
        let draw_bar = DrawingBarLayout::new(cells[0], scale, metrics).unwrap();
        drawing_bar_scene(
            &draw_bar,
            &sample_drawings[0],
            Some(DrawingBarHit::Color(DrawingColor::Teal)),
            &mut scene,
        );
        // Tooltip direkt neben Trendlinie in der linken Leiste.
        let tip_y = (topbar.height as f64) + 85.0 * scale;
        if let Some((anchor, tip)) = toolrail.tooltip_at(18.0 * scale, tip_y, rail_state) {
            tooltip_scene(
                anchor,
                &tip,
                TooltipSide::Right,
                w,
                h,
                scale,
                metrics,
                &mut scene,
            );
        }
        render_ppm(
            &g,
            (w, h, scale),
            Palette::of_theme(theme),
            &scene,
            &out.join(format!("{tag}.ppm")),
        );
    }

    // Arbeitsansicht ohne Maus und Menüs in der Standardgröße und auf
    // einem breiten OLED-Bildschirm. Beide mit künstlichen Werten.
    for (tag, theme, lw, lh, scale) in [
        ("start-standard", Theme::Standard, 1200, 700, 1.0),
        ("start-schwarz", Theme::Black, 1600, 900, 2.0),
    ] {
        let (w, h) = (
            (f64::from(lw) * scale) as u32,
            (f64::from(lh) * scale) as u32,
        );
        let state = TopBarState {
            symbol: "DEMO",
            search_text: None,
            search_invalid: false,
            bar_size: Some(BarSize::M5),
            extended_hours: false,
            grid: Grid::ONE,
            layout_open: false,
            same_size: false,
            list_open: true,
            settings_open: false,
            can_switch: true,
            indicators_open: false,
            chart_style: kw_core::ChartStyle::Candles,
            chart_style_open: false,
            continuous: None,
        };
        let bar = TopBarLayout::new(w, h, scale, metrics, &state).unwrap();
        let rail = ToolRailLayout::new(w, h, bar.height, scale).unwrap();
        let list = SidebarLayout::with_top(w, h, bar.height, scale, metrics).unwrap();
        let area = PlotRect {
            x0: rail.width as i32,
            y0: bar.height as i32,
            width: list.chart_width() - rail.width as u32,
            height: h - bar.height as u32,
        };
        let extras = Extras {
            name: Some("DEMO · 5m".into()),
            show_grid: true,
            show_log: true,
            show_last_price: true,
            ..Extras::default()
        };
        let mut panes = [Pane::new(1, base.clone(), None, metrics)];
        let (mut scene, _) = pane::compose(&mut panes, &[area], area, 0, scale, &[extras]);
        topbar_scene(&bar, &state, None, &mut scene);
        toolrail_scene(&rail, RailState::default(), None, &mut scene);
        sidebar_scene_hover(
            &list,
            crate::watchlist::TITLE,
            &entries,
            0,
            Some(crate::watchlist::HINT),
            None,
            &mut scene,
        );
        add_mark_scene(&list, false, &mut scene);
        render_ppm(
            &g,
            (w, h, scale),
            Palette::of_theme(theme),
            &scene,
            &out.join(format!("{tag}.ppm")),
        );
    }

    // --- 2) 2×2 Raster mit offenem Layout-Popover ---
    {
        let (lw, lh, scale) = (1400.0, 840.0, 2.0);
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let grid = Grid::new(2, 2).unwrap();
        let top_state = TopBarState {
            symbol: "DEMO",
            search_text: None,
            search_invalid: false,
            bar_size: Some(BarSize::M5),
            extended_hours: false,
            grid,
            layout_open: true,
            same_size: true,
            list_open: true,
            settings_open: false,
            can_switch: true,
            indicators_open: false,
            chart_style: kw_core::ChartStyle::Candles,
            chart_style_open: false,
            continuous: None,
        };
        let topbar = TopBarLayout::new(w, h, scale, metrics, &top_state).unwrap();
        let toolrail = ToolRailLayout::new(w, h, topbar.height, scale).unwrap();
        let sidebar = SidebarLayout::with_top(w, h, topbar.height, scale, metrics).unwrap();
        let area = PlotRect {
            x0: toolrail.width as i32,
            y0: topbar.height as i32,
            width: sidebar.chart_width() - toolrail.width as u32,
            height: h - topbar.height as u32,
        };
        let cells = raster::cells(area, grid, raster::separator_px(scale));
        let names = ["DEMO · 5m", "ALFA · 15m", "BETA · 1h", "GAMA · 1D"];
        let mut panes: Vec<Pane> = (0..4)
            .map(|i| {
                let mut p = Pane::new(i as u64 + 1, base.clone(), None, metrics);
                p.raster = true;
                p
            })
            .collect();
        let extras: Vec<Extras> = (0..4)
            .map(|i| Extras {
                status: None,
                lines: Vec::new(),
                name: Some(names[i].into()),
                drawings: (i == 0).then(|| PaneDrawings {
                    bar_seconds: base.bar_size.seconds(),
                    weekend: None,
                    drawings: sample_drawings[..3].to_vec(),
                    ..PaneDrawings::default()
                }),
                auto_hover: false,
                ..Extras::default()
            })
            .collect();
        let (mut scene, _) = pane::compose(&mut panes, &cells, area, 0, scale, &extras);
        topbar_scene(&topbar, &top_state, None, &mut scene);
        toolrail_scene(
            &toolrail,
            RailState {
                active: DrawTool::Trendline,
                has_drawings: true,
                ..RailState::default()
            },
            None,
            &mut scene,
        );
        sidebar_scene_hover(
            &sidebar,
            crate::watchlist::TITLE,
            &entries,
            0,
            Some(crate::watchlist::HINT),
            None,
            &mut scene,
        );
        add_mark_scene(&sidebar, false, &mut scene);
        let pop = LayoutPopoverLayout::new(topbar.layout_box.unwrap(), w, h, scale, metrics, true)
            .unwrap();
        layout_popover_scene(
            &pop,
            grid,
            GridSync {
                size: true,
                symbol: false,
                crosshair: true,
            },
            Some(LayoutPopoverHit::Grid(Grid::new(3, 2).unwrap())),
            &mut scene,
        );
        render_ppm(
            &g,
            (w, h, scale),
            Palette::default(),
            &scene,
            &out.join("2x2-layout-popover.ppm"),
        );
    }

    // --- 3) 1×1 mit offenem Such-Dropdown ---
    {
        let (lw, lh, scale) = (1280.0, 760.0, 2.0);
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let top_state = TopBarState {
            symbol: "DEMO",
            search_text: Some("ALF"),
            search_invalid: false,
            bar_size: Some(BarSize::M5),
            extended_hours: false,
            grid: Grid::ONE,
            layout_open: false,
            same_size: false,
            list_open: true,
            settings_open: false,
            can_switch: true,
            indicators_open: false,
            chart_style: kw_core::ChartStyle::Candles,
            chart_style_open: false,
            continuous: None,
        };
        let topbar = TopBarLayout::new(w, h, scale, metrics, &top_state).unwrap();
        let toolrail = ToolRailLayout::new(w, h, topbar.height, scale).unwrap();
        let sidebar = SidebarLayout::with_top(w, h, topbar.height, scale, metrics).unwrap();
        let area = PlotRect {
            x0: toolrail.width as i32,
            y0: topbar.height as i32,
            width: sidebar.chart_width() - toolrail.width as u32,
            height: h - topbar.height as u32,
        };
        let cells = raster::cells(area, Grid::ONE, raster::separator_px(scale));
        let mut panes = vec![Pane::new(1, base.clone(), None, metrics)];
        let extras = vec![Extras {
            status: None,
            lines: Vec::new(),
            name: Some("DEMO · 5m".into()),
            drawings: None,
            auto_hover: false,
            ..Extras::default()
        }];
        let (mut scene, _) = pane::compose(&mut panes, &cells, area, 0, scale, &extras);
        topbar_scene(&topbar, &top_state, None, &mut scene);
        toolrail_scene(&toolrail, RailState::default(), None, &mut scene);
        sidebar_scene_hover(
            &sidebar,
            crate::watchlist::TITLE,
            &entries,
            0,
            Some(crate::watchlist::HINT),
            None,
            &mut scene,
        );
        add_mark_scene(&sidebar, false, &mut scene);
        let choices = [
            "ALFA  Aktie · NASDAQ  ALFA TECH CORP",
            "ALFB  Aktie · NYSE  ALFA BIOSCIENCE",
            "ALFC  Future · CME  ALFA INDEX FUT",
        ];
        let header = kw_core::topbar::SEARCH_KEYS;
        let dd = SearchDropdownLayout::new(
            topbar.symbol_box,
            topbar.height,
            w,
            h,
            scale,
            metrics,
            header,
            &choices,
        )
        .unwrap();
        search_dropdown_scene(&dd, header, false, &choices, Some(0), Some(1), &mut scene);
        render_ppm(
            &g,
            (w, h, scale),
            Palette::default(),
            &scene,
            &out.join("1x1-search-dropdown.ppm"),
        );
    }

    // --- 4) Schmales Fenster (ohne Watchlist, kompakte Leisten) ---
    {
        let (lw, lh, scale) = (460.0, 320.0, 2.0);
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let top_state = TopBarState {
            symbol: "DEMO",
            search_text: None,
            search_invalid: false,
            bar_size: Some(BarSize::M5),
            extended_hours: false,
            grid: Grid::ONE,
            layout_open: false,
            same_size: false,
            list_open: false,
            settings_open: false,
            can_switch: true,
            indicators_open: false,
            chart_style: kw_core::ChartStyle::Candles,
            chart_style_open: false,
            continuous: None,
        };
        let topbar = TopBarLayout::new(w, h, scale, metrics, &top_state).unwrap();
        let toolrail = ToolRailLayout::new(w, h, topbar.height, scale).unwrap();
        let area = PlotRect {
            x0: toolrail.width as i32,
            y0: topbar.height as i32,
            width: w - toolrail.width as u32,
            height: h - topbar.height as u32,
        };
        let cells = raster::cells(area, Grid::ONE, raster::separator_px(scale));
        let mut panes = vec![Pane::new(1, base.clone(), None, metrics)];
        let extras = vec![Extras {
            status: DrawTool::Trendline.hint().map(str::to_owned),
            lines: Vec::new(),
            name: Some("DEMO · 5m".into()),
            drawings: Some(PaneDrawings {
                bar_seconds: base.bar_size.seconds(),
                weekend: None,
                drawings: sample_drawings[..3].to_vec(),
                ..PaneDrawings::default()
            }),
            auto_hover: false,
            ..Extras::default()
        }];
        let (mut scene, _) = pane::compose(&mut panes, &cells, area, 0, scale, &extras);
        topbar_scene(&topbar, &top_state, None, &mut scene);
        toolrail_scene(
            &toolrail,
            RailState {
                active: DrawTool::Trendline,
                has_drawings: true,
                ..RailState::default()
            },
            None,
            &mut scene,
        );
        render_ppm(
            &g,
            (w, h, scale),
            Palette::default(),
            &scene,
            &out.join("narrow-min.ppm"),
        );
    }
    println!("Layout- und Zeichnungs-Snapshots unter {}", out.display());
}

#[test]
#[ignore = "von Hand: legt Bilder unter captures/indikatoren/ ab"]
fn snapshot_indikatoren() {
    use kw_core::raster::{self, Grid};
    use kw_core::{
        BarSize, Indicator, IndicatorMenuLayout, PlotRect, Theme, TopBarHit, TopBarLayout,
        TopBarState, indicator_menu_scene, topbar_scene,
    };

    use crate::pane::{self, Extras, Pane};

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("captures/indikatoren");
    std::fs::create_dir_all(&out).unwrap();
    let g = Headless::new().expect("Grafikadapter");
    let metrics = kw_render::metrics();
    let base = Chart::synthetic();
    let extra = |name: &str| Extras {
        status: None,
        lines: Vec::new(),
        name: Some(name.into()),
        drawings: None,
        auto_hover: false,
        ..Extras::default()
    };
    let full = [
        Indicator::Volume,
        Indicator::Sma(20),
        Indicator::Ema(50),
        Indicator::Vwap,
        Indicator::Bollinger(20, 20),
        Indicator::Rsi(14),
        Indicator::Atr(14),
    ];

    // 1) Ein Chart mit allen Indikatoren, Fadenkreuz in der Fläche des RSI
    //    und offenem Menü; hell und schwarz.
    for (tag, theme, menu) in [
        ("1x1-standard", Theme::Standard, true),
        ("1x1-schwarz", Theme::Black, false),
    ] {
        let (lw, lh, scale) = (1400.0, 840.0, 2.0);
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let top_state = TopBarState {
            symbol: "DEMO",
            search_text: None,
            search_invalid: false,
            bar_size: Some(BarSize::M1),
            extended_hours: false,
            grid: Grid::ONE,
            layout_open: false,
            same_size: false,
            list_open: false,
            settings_open: false,
            can_switch: true,
            indicators_open: menu,
            chart_style: kw_core::ChartStyle::Candles,
            chart_style_open: false,
            continuous: None,
        };
        let topbar = TopBarLayout::new(w, h, scale, metrics, &top_state).unwrap();
        let area = PlotRect {
            x0: 0,
            y0: topbar.height as i32,
            width: w,
            height: h - topbar.height as u32,
        };
        let cells = raster::cells(area, Grid::ONE, raster::separator_px(scale));
        let mut p = Pane::new(1, base.clone(), None, metrics);
        p.set_indicators(&full);
        let layout = p.layout(cells[0], scale);
        let rsi = layout.pane_rect(0).expect("Fläche des RSI");
        let x = f64::from(layout.plot.width) * 0.7;
        let y = f64::from(rsi.y0) + f64::from(rsi.height) * 0.3;
        p.input(Input::CursorMoved { x, y }, cells[0], scale);
        let mut panes = vec![p];
        let (mut scene, _) =
            pane::compose(&mut panes, &cells, area, 0, scale, &[extra("DEMO · 1m")]);
        topbar_scene(
            &topbar,
            &top_state,
            menu.then_some(TopBarHit::Indicators),
            &mut scene,
        );
        if menu {
            let library = kw_core::indicator_menu::Library {
                mark: Some(Indicator::Ema(20)),
                ..Default::default()
            };
            let m = IndicatorMenuLayout::new(w, h, scale, metrics, &full, &library).unwrap();
            indicator_menu_scene(&m, None, &mut scene);
        }
        render_ppm(
            &g,
            (w, h, scale),
            Palette::of_theme(theme),
            &scene,
            &out.join(format!("{tag}.ppm")),
        );
    }

    // 2) Raster 2×2 mit eigener Wahl je Zelle; in kleinen Zellen fallen
    //    die Unterflächen weg.
    for (tag, lw, lh) in [("2x2", 1400.0, 840.0), ("2x2-klein", 900.0, 520.0)] {
        let scale = 1.0;
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let grid = Grid::new(2, 2).unwrap();
        let area = PlotRect {
            x0: 0,
            y0: 0,
            width: w,
            height: h,
        };
        let cells = raster::cells(area, grid, raster::separator_px(scale));
        let choices: [&[Indicator]; 4] = [
            &[Indicator::Volume, Indicator::Sma(20), Indicator::Sma(200)],
            &[Indicator::Rsi(14), Indicator::Rsi(2)],
            &[Indicator::Volume, Indicator::Vwap, Indicator::Atr(14)],
            &[],
        ];
        let mut panes: Vec<Pane> = choices
            .iter()
            .enumerate()
            .map(|(i, list)| {
                let mut p = Pane::new(i as u64 + 1, base.clone(), None, metrics);
                p.raster = true;
                p.set_indicators(list);
                p
            })
            .collect();
        let extras: Vec<Extras> = (0..4).map(|i| extra(&format!("DEMO {i}"))).collect();
        let (scene, _) = pane::compose(&mut panes, &cells, area, 1, scale, &extras);
        render_ppm(
            &g,
            (w, h, scale),
            Palette::of_theme(Theme::Standard),
            &scene,
            &out.join(format!("{tag}.ppm")),
        );
    }
}

/// Die Bibliothek auf künstlichen Daten, mit denselben Layouts, die auch
/// Mausklicks und die Zeichnung des aktiven Charts verwenden.
#[test]
#[ignore = "von Hand: legt Bilder unter captures/bibliothek/ ab"]
fn snapshot_bibliothek() {
    use crate::pane::{Extras, Pane};
    use kw_core::indicator_menu::{Editor, Favorites, Filter, Library};
    use kw_core::indicators::Category;
    use kw_core::{
        Indicator::*, IndicatorMenuLayout, PlotRect, Theme, TopBarHit, TopBarLayout, TopBarState,
        indicator_menu_scene, topbar_scene,
    };
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../captures/bibliothek");
    std::fs::create_dir_all(&out).unwrap();
    let g = Headless::new().unwrap();
    let metrics = kw_render::metrics();
    let mut chart = Chart::synthetic();
    chart.bars.truncate(1200);
    for (name, width, height, scale) in [
        ("bibliothek", 1280, 800, 1.0),
        ("treffer", 940, 620, 1.25),
        ("trend", 1024, 800, 1.0),
        ("aktiv", 830, 600, 1.5),
        ("favoriten", 650, 540, 1.0),
        ("klein", 360, 240, 1.5),
        ("parameter", 1040, 680, 1.0),
        ("felder", 360, 240, 1.5),
        ("kurs", 1280, 800, 1.0),
        ("wolke", 1280, 800, 1.0),
        ("volumen", 1280, 800, 1.0),
    ] {
        let (w, h) = (
            (width as f64 * scale) as u32,
            (height as f64 * scale) as u32,
        );
        let show = !matches!(name, "kurs" | "volumen" | "wolke");
        let state = TopBarState {
            symbol: "DEMO",
            bar_size: Some(chart.bar_size),
            search_text: None,
            search_invalid: false,
            grid: kw_core::Grid::ONE,
            extended_hours: false,
            layout_open: false,
            same_size: false,
            list_open: false,
            settings_open: false,
            can_switch: true,
            indicators_open: show,
            chart_style: Default::default(),
            chart_style_open: false,
            continuous: None,
        };
        let topbar = TopBarLayout::new(w, h, scale, metrics, &state).unwrap();
        let cell = PlotRect {
            x0: 0,
            y0: topbar.height as i32,
            width: w,
            height: h - topbar.height as u32,
        };
        let mut pane = Pane::new(1, chart.clone(), None, metrics);
        let list = match name {
            "kurs" => vec![
                Volume,
                Supertrend(10, 30),
                Keltner(20, 10, 20),
                Adx(14),
                Stochastic(14, 3, 3),
            ],
            "volumen" => vec![Volume, Vwma(20), Obv, Mfi(14), Cmf(20)],
            "wolke" => vec![Ichimoku(9, 26, 52, 26), ParabolicSar(2, 20), WilliamsR(14)],
            _ => vec![Volume, Sma(50), Sma(200), Ema(20), StochRsi(14, 14, 3, 3)],
        };
        pane.set_indicators(&list);
        if !show {
            pane.input(Input::CursorMoved { x: 810., y: 240. }, cell, scale);
        }
        let (mut scene, _) = pane.scene_with(
            cell,
            scale,
            &Extras {
                name: Some("DEMO · 1m".into()),
                show_grid: true,
                ..Default::default()
            },
            None,
        );
        scene.translate(0, cell.y0);
        topbar_scene(
            &topbar,
            &state,
            show.then_some(TopBarHit::Indicators),
            &mut scene,
        );
        if show {
            let mut library = Library {
                favorites: Favorites::parse("sma,vwap,rsi,st,macd,stochrsi"),
                ..Default::default()
            };
            match name {
                "treffer" => library.input("stoch", &list),
                "trend" => library.filter = Filter::Category(Category::Trend),
                "aktiv" => library.filter = Filter::Active,
                "favoriten" => library.filter = Filter::Favorites,
                "parameter" | "felder" => library.editor = Editor::new(StochRsi(14, 14, 3, 3)),
                _ => {}
            }
            let layout = IndicatorMenuLayout::new(w, h, scale, metrics, &list, &library).unwrap();
            indicator_menu_scene(&layout, None, &mut scene);
        }
        for theme in Theme::ALL {
            render_ppm(
                &g,
                (w, h, scale),
                Palette::of_theme(theme),
                &scene,
                &out.join(format!("{name}-{}.ppm", theme.word())),
            );
        }
    }
}

/// Das Menü der Einstellungen in seinen Fassungen von geräumig bis knapp,
/// jeweils in beiden Farben, am Mac mit dem Eintrag „Mobilgeräte“.
#[test]
#[ignore = "von Hand: legt Bilder unter captures/einstellungen/ ab"]
fn snapshot_einstellungen() {
    use kw_core::settings::settings_scene_hover;
    use kw_core::{Settings, SettingsHit, SettingsLayout, Theme};
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../captures/einstellungen");
    std::fs::create_dir_all(&out).unwrap();
    let g = Headless::new().unwrap();
    let metrics = kw_render::metrics();
    for (name, width, height, scale) in [
        ("geraeumig", 900., 760., 2.0),
        ("mittel", 700., 620., 1.5),
        ("knapp", 560., 440., 1.0),
        ("zwei-spalten", 760., 260., 1.5),
        ("klein", 360., 240., 2.0),
    ] {
        let (w, h) = ((width * scale) as u32, (height * scale) as u32);
        for theme in Theme::ALL {
            let settings = Settings {
                theme,
                key_levels: true,
                ..Settings::default()
            };
            let mut menu = SettingsLayout::new(w, h, scale, metrics, &settings).unwrap();
            #[cfg(target_os = "macos")]
            menu.enable_mobile();
            let mut scene = kw_core::Scene::default();
            let hover = (name == "geraeumig").then_some(SettingsHit::ExtendedHours(true));
            settings_scene_hover(&menu, hover, &mut scene);
            render_ppm(
                &g,
                (w, h, scale),
                Palette::of_theme(theme),
                &scene,
                &out.join(format!("{name}-{}.ppm", theme.word())),
            );
        }
    }
}

/// Analyse: MACD in seiner Fläche (Linie, Signal, Histogramm um die
/// Nulllinie) und Volumenprofil des sichtbaren Bereichs am rechten Rand.
/// `cargo test -p kerzen-watch -- --ignored --nocapture snapshot_analyse`
/// legt Bilder unter `captures/analyse/` ab (nur künstliche Daten).
#[test]
#[ignore = "von Hand: legt Bilder unter captures/analyse/ ab"]
fn snapshot_analyse() {
    use kw_core::raster::{self, Grid};
    use kw_core::{
        BarSize, Indicator, IndicatorMenuLayout, PlotRect, Theme, TopBarHit, TopBarLayout,
        TopBarState, indicator_menu_scene, topbar_scene,
    };

    use crate::pane::{self, Extras, Pane};

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("captures/analyse");
    std::fs::create_dir_all(&out).unwrap();
    let g = Headless::new().expect("Grafikadapter");
    let metrics = kw_render::metrics();
    let base = Chart::synthetic();
    // Dieselben Kerzen ohne Volumen, wie bei einem Index: kein Profil.
    let mut index = base.clone();
    for b in &mut index.bars {
        b.volume = 0.0;
    }
    let extra = |name: &str| Extras {
        status: None,
        lines: Vec::new(),
        name: Some(name.into()),
        drawings: None,
        auto_hover: false,
        ..Extras::default()
    };
    let list = [
        Indicator::Volume,
        Indicator::VolumeProfile(24),
        Indicator::Sma(20),
        Indicator::Macd(12, 26, 9),
    ];

    // 1) Ein Chart mit Profil und MACD: hell mit offenem Menü und
    //    Fadenkreuz in der Fläche des MACD, schwarz mit Fadenkreuz in den
    //    Kerzen, dazu weit herausgezoomt (viele Kerzen je Pixel) und ohne
    //    Volumen.
    for (tag, theme, menu, chart, zoom_out, cursor_in_pane) in [
        ("1x1-standard", Theme::Standard, true, &base, 0, true),
        ("1x1-schwarz", Theme::Black, false, &base, 0, false),
        ("1x1-weit", Theme::Standard, false, &base, 6, true),
        ("1x1-index", Theme::Standard, false, &index, 0, true),
    ] {
        let (lw, lh, scale) = (1400.0, 840.0, 2.0);
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let top_state = TopBarState {
            symbol: "DEMO",
            search_text: None,
            search_invalid: false,
            bar_size: Some(BarSize::M1),
            extended_hours: false,
            grid: Grid::ONE,
            layout_open: false,
            same_size: false,
            list_open: false,
            settings_open: false,
            can_switch: true,
            indicators_open: menu,
            chart_style: kw_core::ChartStyle::Candles,
            chart_style_open: false,
            continuous: None,
        };
        let topbar = TopBarLayout::new(w, h, scale, metrics, &top_state).unwrap();
        let area = PlotRect {
            x0: 0,
            y0: topbar.height as i32,
            width: w,
            height: h - topbar.height as u32,
        };
        let cells = raster::cells(area, Grid::ONE, raster::separator_px(scale));
        let mut p = Pane::new(1, chart.clone(), None, metrics);
        p.set_indicators(&list);
        let layout = p.layout(cells[0], scale);
        let pane_rect = layout.pane_rect(0).expect("Fläche des MACD");
        let x = f64::from(layout.plot.width) * 0.6;
        p.input(Input::CursorMoved { x, y: 200.0 }, cells[0], scale);
        for _ in 0..zoom_out {
            p.input(Input::Pinch(-0.5), cells[0], scale);
        }
        let y = if cursor_in_pane {
            f64::from(pane_rect.y0) + f64::from(pane_rect.height) * 0.3
        } else {
            f64::from(layout.plot.height) * 0.4
        };
        p.input(Input::CursorMoved { x, y }, cells[0], scale);
        let mut panes = vec![p];
        let (mut scene, _) =
            pane::compose(&mut panes, &cells, area, 0, scale, &[extra("DEMO · 1m")]);
        topbar_scene(
            &topbar,
            &top_state,
            menu.then_some(TopBarHit::Indicators),
            &mut scene,
        );
        if menu {
            let library = kw_core::indicator_menu::Library {
                mark: Some(Indicator::VolumeProfile(24)),
                ..Default::default()
            };
            let m = IndicatorMenuLayout::new(w, h, scale, metrics, &list, &library).unwrap();
            indicator_menu_scene(&m, None, &mut scene);
        }
        render_ppm(
            &g,
            (w, h, scale),
            Palette::of_theme(theme),
            &scene,
            &out.join(format!("{tag}.ppm")),
        );
    }

    // 2) Raster 2×2 mit eigener Wahl je Zelle; in kleinen Zellen fallen
    //    die Unterflächen weg, das Profil bleibt.
    for (tag, lw, lh) in [("2x2", 1400.0, 840.0), ("2x2-klein", 900.0, 520.0)] {
        let scale = 1.0;
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let grid = Grid::new(2, 2).unwrap();
        let area = PlotRect {
            x0: 0,
            y0: 0,
            width: w,
            height: h,
        };
        let cells = raster::cells(area, grid, raster::separator_px(scale));
        let choices: [&[Indicator]; 4] = [
            &[Indicator::VolumeProfile(24)],
            &[Indicator::Macd(12, 26, 9)],
            &[
                Indicator::Volume,
                Indicator::VolumeProfile(12),
                Indicator::Macd(5, 35, 5),
                Indicator::Rsi(14),
            ],
            &[Indicator::Ema(20), Indicator::VolumeProfile(60)],
        ];
        let mut panes: Vec<Pane> = choices
            .iter()
            .enumerate()
            .map(|(i, list)| {
                let mut p = Pane::new(i as u64 + 1, base.clone(), None, metrics);
                p.raster = true;
                p.set_indicators(list);
                p
            })
            .collect();
        let extras: Vec<Extras> = (0..4).map(|i| extra(&format!("DEMO {i}"))).collect();
        let (scene, _) = pane::compose(&mut panes, &cells, area, 1, scale, &extras);
        render_ppm(
            &g,
            (w, h, scale),
            Palette::of_theme(Theme::Standard),
            &scene,
            &out.join(format!("{tag}.ppm")),
        );
    }
    println!("Analyse-Bilder unter {}", out.display());
}

/// Pivots im Chart: hell mit offenem Menü, schwarz, weit herausgezoomt und
/// im Raster. `cargo test -p kerzen-watch -- --ignored snapshot_pivots`
#[test]
#[ignore = "von Hand: legt Bilder unter captures/pivots/ ab"]
fn snapshot_pivots() {
    use kw_core::raster::{self, Grid};
    use kw_core::{
        BarSize, Indicator, IndicatorMenuLayout, PlotRect, Theme, TopBarHit, TopBarLayout,
        TopBarState, indicator_menu_scene, topbar_scene,
    };

    use crate::pane::{self, Extras, Pane};

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("captures/pivots");
    std::fs::create_dir_all(&out).unwrap();
    let g = Headless::new().expect("Grafikadapter");
    let metrics = kw_render::metrics();
    let base = Chart::synthetic();
    let extra = |name: &str| Extras {
        status: None,
        lines: Vec::new(),
        name: Some(name.into()),
        drawings: None,
        auto_hover: false,
        ..Extras::default()
    };
    let list = [
        Indicator::Volume,
        Indicator::Sma(20),
        Indicator::Pivots(10, 10),
    ];

    // 1) Ein Chart: hell mit offenem Menü, schwarz, weit herausgezoomt.
    for (tag, theme, menu, zoom_out) in [
        ("1x1-standard", Theme::Standard, true, 0),
        ("1x1-schwarz", Theme::Black, false, 0),
        ("1x1-weit", Theme::Standard, false, 6),
    ] {
        let (lw, lh, scale) = (1400.0, 840.0, 2.0);
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let top_state = TopBarState {
            symbol: "DEMO",
            search_text: None,
            search_invalid: false,
            bar_size: Some(BarSize::M1),
            extended_hours: false,
            grid: Grid::ONE,
            layout_open: false,
            same_size: false,
            list_open: false,
            settings_open: false,
            can_switch: true,
            indicators_open: menu,
            chart_style: kw_core::ChartStyle::Candles,
            chart_style_open: false,
            continuous: None,
        };
        let topbar = TopBarLayout::new(w, h, scale, metrics, &top_state).unwrap();
        let area = PlotRect {
            x0: 0,
            y0: topbar.height as i32,
            width: w,
            height: h - topbar.height as u32,
        };
        let cells = raster::cells(area, Grid::ONE, raster::separator_px(scale));
        let mut p = Pane::new(1, base.clone(), None, metrics);
        p.set_indicators(&list);
        let layout = p.layout(cells[0], scale);
        let x = f64::from(layout.plot.width) * 0.6;
        let y = f64::from(layout.plot.height) * 0.4;
        p.input(Input::CursorMoved { x, y }, cells[0], scale);
        for _ in 0..zoom_out {
            p.input(Input::Pinch(-0.5), cells[0], scale);
        }
        p.input(Input::CursorMoved { x, y }, cells[0], scale);
        let mut panes = vec![p];
        let (mut scene, _) =
            pane::compose(&mut panes, &cells, area, 0, scale, &[extra("DEMO · 1m")]);
        topbar_scene(
            &topbar,
            &top_state,
            menu.then_some(TopBarHit::Indicators),
            &mut scene,
        );
        if menu {
            let library = kw_core::indicator_menu::Library {
                mark: Some(Indicator::Pivots(10, 10)),
                ..Default::default()
            };
            let m = IndicatorMenuLayout::new(w, h, scale, metrics, &list, &library).unwrap();
            indicator_menu_scene(&m, None, &mut scene);
        }
        render_ppm(
            &g,
            (w, h, scale),
            Palette::of_theme(theme),
            &scene,
            &out.join(format!("{tag}.ppm")),
        );
    }

    // 2) Raster 2×2 mit verschiedenen Seiten je Zelle.
    let scale = 1.0;
    let (w, h) = (1400, 840);
    let grid = Grid::new(2, 2).unwrap();
    let area = PlotRect {
        x0: 0,
        y0: 0,
        width: w,
        height: h,
    };
    let cells = raster::cells(area, grid, raster::separator_px(scale));
    let choices: [&[Indicator]; 4] = [
        &[Indicator::Pivots(10, 10)],
        &[Indicator::Pivots(3, 3)],
        &[Indicator::Volume, Indicator::Pivots(20, 5)],
        &[
            Indicator::Ema(20),
            Indicator::Pivots(5, 5),
            Indicator::Pivots(30, 30),
        ],
    ];
    let mut panes: Vec<Pane> = choices
        .iter()
        .enumerate()
        .map(|(i, list)| {
            let mut p = Pane::new(i as u64 + 1, base.clone(), None, metrics);
            p.raster = true;
            p.set_indicators(list);
            p
        })
        .collect();
    let extras: Vec<Extras> = (0..4).map(|i| extra(&format!("DEMO {i}"))).collect();
    let (scene, _) = pane::compose(&mut panes, &cells, area, 1, scale, &extras);
    render_ppm(
        &g,
        (w, h, scale),
        Palette::of_theme(Theme::Standard),
        &scene,
        &out.join("2x2.ppm"),
    );
    println!("Pivot-Bilder unter {}", out.display());
}

/// TD Sequential: Zahlen von Setup und Countdown, TDST-Linien, Menü.
/// `cargo test -p kerzen-watch -- --ignored --nocapture snapshot_td`
#[test]
#[ignore = "von Hand: legt Bilder unter captures/td/ ab"]
fn snapshot_td() {
    use kw_core::raster::{self, Grid};
    use kw_core::{
        BarSize, Indicator, IndicatorMenuLayout, PlotRect, Theme, TopBarHit, TopBarLayout,
        TopBarState, indicator_menu_scene, topbar_scene,
    };

    use crate::pane::{self, Extras, Pane};

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("captures/td");
    std::fs::create_dir_all(&out).unwrap();
    let g = Headless::new().expect("Grafikadapter");
    let metrics = kw_render::metrics();
    let base = Chart::synthetic();
    let extra = |name: &str| Extras {
        status: None,
        lines: Vec::new(),
        name: Some(name.into()),
        drawings: None,
        auto_hover: false,
        ..Extras::default()
    };
    let list = [Indicator::Volume, Indicator::TdSequential];

    // 1) Ein Chart: hell mit offenem Menü, nah, schwarz, weit herausgezoomt
    //    (negativ: hineingezoomt).
    for (tag, theme, menu, zoom_out) in [
        ("1x1-standard", Theme::Standard, true, 0),
        ("1x1-nah", Theme::Standard, false, -3),
        ("1x1-schwarz", Theme::Black, false, -2),
        ("1x1-weit", Theme::Standard, false, 6_i32),
    ] {
        let (lw, lh, scale) = (1400.0, 840.0, 2.0);
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let top_state = TopBarState {
            symbol: "DEMO",
            search_text: None,
            search_invalid: false,
            bar_size: Some(BarSize::M1),
            extended_hours: false,
            grid: Grid::ONE,
            layout_open: false,
            same_size: false,
            list_open: false,
            settings_open: false,
            can_switch: true,
            indicators_open: menu,
            chart_style: kw_core::ChartStyle::Candles,
            chart_style_open: false,
            continuous: None,
        };
        let topbar = TopBarLayout::new(w, h, scale, metrics, &top_state).unwrap();
        let area = PlotRect {
            x0: 0,
            y0: topbar.height as i32,
            width: w,
            height: h - topbar.height as u32,
        };
        let cells = raster::cells(area, Grid::ONE, raster::separator_px(scale));
        let mut p = Pane::new(1, base.clone(), None, metrics);
        p.set_indicators(&list);
        let layout = p.layout(cells[0], scale);
        let x = f64::from(layout.plot.width) * 0.6;
        let y = f64::from(layout.plot.height) * 0.4;
        p.input(Input::CursorMoved { x, y }, cells[0], scale);
        for _ in 0..zoom_out.unsigned_abs() {
            let zoom = if zoom_out > 0 { -0.5 } else { 0.5 };
            p.input(Input::Pinch(zoom), cells[0], scale);
        }
        p.input(Input::CursorMoved { x, y }, cells[0], scale);
        let mut panes = vec![p];
        let (mut scene, _) =
            pane::compose(&mut panes, &cells, area, 0, scale, &[extra("DEMO · 1m")]);
        topbar_scene(
            &topbar,
            &top_state,
            menu.then_some(TopBarHit::Indicators),
            &mut scene,
        );
        if menu {
            let library = kw_core::indicator_menu::Library {
                mark: Some(Indicator::TdSequential),
                ..Default::default()
            };
            let m = IndicatorMenuLayout::new(w, h, scale, metrics, &list, &library).unwrap();
            indicator_menu_scene(&m, None, &mut scene);
        }
        render_ppm(
            &g,
            (w, h, scale),
            Palette::of_theme(theme),
            &scene,
            &out.join(format!("{tag}.ppm")),
        );
    }

    // 2) Raster 2×2 mit verschiedenen Seiten je Zelle.
    let scale = 1.0;
    let (w, h) = (1400, 840);
    let grid = Grid::new(2, 2).unwrap();
    let area = PlotRect {
        x0: 0,
        y0: 0,
        width: w,
        height: h,
    };
    let cells = raster::cells(area, grid, raster::separator_px(scale));
    let choices: [&[Indicator]; 4] = [
        &[Indicator::TdSequential],
        &[Indicator::TdSequential, Indicator::Pivots(10, 10)],
        &[Indicator::Volume, Indicator::TdSequential],
        &[
            Indicator::Ema(20),
            Indicator::TdSequential,
            Indicator::Pivots(3, 3),
        ],
    ];
    let mut panes: Vec<Pane> = choices
        .iter()
        .enumerate()
        .map(|(i, list)| {
            let mut p = Pane::new(i as u64 + 1, base.clone(), None, metrics);
            p.raster = true;
            p.set_indicators(list);
            p
        })
        .collect();
    let extras: Vec<Extras> = (0..4).map(|i| extra(&format!("DEMO {i}"))).collect();
    let (scene, _) = pane::compose(&mut panes, &cells, area, 1, scale, &extras);
    render_ppm(
        &g,
        (w, h, scale),
        Palette::of_theme(Theme::Standard),
        &scene,
        &out.join("2x2.ppm"),
    );
    println!("TD-Bilder unter {}", out.display());
}

/// Jahreseröffnungen: die neueste als Linie `YO 2026` über den ganzen
/// Chart, ältere als Stücke über ihr Jahr. Minutenchart hell mit offenem
/// Menü, Tageschart über drei Jahre hell und schwarz, Raster 2×2.
/// `cargo test -p kerzen-watch -- --ignored snapshot_yo`
#[test]
#[ignore = "von Hand: legt Bilder unter captures/yo/ ab"]
fn snapshot_yo() {
    use kw_core::raster::{self, Grid};
    use kw_core::{
        Bar, BarSize, Indicator, IndicatorMenuLayout, InstrumentKind, PlotRect, Theme, TopBarHit,
        TopBarLayout, TopBarState, YearOpen, first_bar, indicator_menu_scene, topbar_scene,
        year_span,
    };

    use crate::pane::{self, Extras, Pane, PaneYears};

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("captures/yo");
    std::fs::create_dir_all(&out).unwrap();
    let g = Headless::new().expect("Grafikadapter");
    let metrics = kw_render::metrics();
    let list = [Indicator::Volume, Indicator::YearlyOpen];
    let extra = |name: &str, p: &Pane| Extras {
        status: None,
        lines: p.year_open_line().into_iter().collect(),
        name: Some(name.into()),
        drawings: None,
        auto_hover: false,
        ..Extras::default()
    };
    let top_state = |bar_size, menu| TopBarState {
        symbol: "DEMO",
        search_text: None,
        search_invalid: false,
        bar_size: Some(bar_size),
        extended_hours: false,
        grid: Grid::ONE,
        layout_open: false,
        same_size: false,
        list_open: false,
        settings_open: false,
        can_switch: true,
        indicators_open: menu,
        chart_style: kw_core::ChartStyle::Candles,
        chart_style_open: false,
        continuous: None,
    };

    // Minutenchart: nur die Linie des laufenden Jahres, mitten in den
    // letzten 30 Kerzen.
    let minutes = Chart::synthetic();
    let recent = &minutes.bars[minutes.bars.len().saturating_sub(30)..];
    let lo = recent.iter().map(|b| b.low).fold(f64::INFINITY, f64::min);
    let hi = recent
        .iter()
        .map(|b| b.high)
        .fold(f64::NEG_INFINITY, f64::max);
    let minute_open = ((lo + hi) / 2.0 / minutes.min_tick).round() * minutes.min_tick;

    // Tageschart vom 2.1.2024 bis 8.12.2026: Wellen mit Anstieg.
    let zone = kw_core::tz::exchange_zone("US/Eastern").unwrap();
    let mut d = jiff::civil::date(2024, 1, 2);
    let mut days = Vec::new();
    while d <= jiff::civil::date(2026, 12, 8) {
        if d.weekday().to_monday_one_offset() <= 5 && !(d.month() == 1 && d.day() == 1) {
            days.push(d);
        }
        d = d.tomorrow().unwrap();
    }
    let bars: Vec<Bar> = days
        .iter()
        .enumerate()
        .map(|(i, day)| {
            let t = i as f64;
            let base = 420.0 + 0.18 * t + 28.0 * (t / 41.0).sin() + 9.0 * (t / 7.3).cos();
            let cent = |v: f64| (v * 100.0).round() / 100.0;
            let open = cent(base - 2.5 * (t / 1.7).sin());
            let close = cent(base + 2.5 * (t / 1.3).cos());
            Bar {
                time: day
                    .to_zoned_datetime(zone.clone())
                    .unwrap()
                    .timestamp()
                    .as_second(),
                open,
                high: cent(open.max(close) + 3.0 + (t / 3.1).sin().abs() * 3.0),
                low: cent(open.min(close) - 3.0 - (t / 2.7).cos().abs() * 3.0),
                close,
                volume: 1.0e6,
            }
        })
        .collect();
    let daily_opens: Vec<YearOpen> = [2024, 2025, 2026]
        .into_iter()
        .map(|year| {
            let b = first_bar(&bars, year_span(year, &zone).unwrap()).unwrap();
            YearOpen {
                year,
                time: b.time,
                open: b.open,
            }
        })
        .collect();
    let daily = Chart {
        title: "DEMO".into(),
        bars,
        min_tick: 0.01,
        time_zone: zone.clone(),
        bar_size: BarSize::D1,
        kind: InstrumentKind::Stock,
    };

    let cases = [
        (
            "1x1-minuten",
            Theme::Standard,
            true,
            &minutes,
            vec![YearOpen {
                year: 2026,
                time: 0,
                open: minute_open,
            }],
            0,
        ),
        (
            "1x1-tage",
            Theme::Standard,
            false,
            &daily,
            daily_opens.clone(),
            4,
        ),
        (
            "1x1-tage-schwarz",
            Theme::Black,
            false,
            &daily,
            daily_opens.clone(),
            4,
        ),
    ];
    for (tag, theme, menu, chart, opens, zoom_out) in cases {
        let (lw, lh, scale) = (1400.0, 840.0, 2.0);
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let state = top_state(chart.bar_size, menu);
        let topbar = TopBarLayout::new(w, h, scale, metrics, &state).unwrap();
        let area = PlotRect {
            x0: 0,
            y0: topbar.height as i32,
            width: w,
            height: h - topbar.height as u32,
        };
        let cells = raster::cells(area, Grid::ONE, raster::separator_px(scale));
        let mut p = Pane::new(1, chart.clone(), None, metrics);
        p.set_indicators(&list);
        p.year_opens = Some(PaneYears {
            con_id: 1,
            revision: 0,
            checked_at: 0,
            opens,
        });
        let layout = p.layout(cells[0], scale);
        let (x, y) = (
            f64::from(layout.plot.width) * 0.6,
            f64::from(layout.plot.height) * 0.4,
        );
        p.input(Input::CursorMoved { x, y }, cells[0], scale);
        for _ in 0..zoom_out {
            p.input(Input::Pinch(-0.5), cells[0], scale);
        }
        let name = format!("DEMO · {}", chart.bar_size.label());
        let extras = [extra(&name, &p)];
        let mut panes = vec![p];
        let (mut scene, _) = pane::compose(&mut panes, &cells, area, 0, scale, &extras);
        topbar_scene(
            &topbar,
            &state,
            menu.then_some(TopBarHit::Indicators),
            &mut scene,
        );
        if menu {
            let library = kw_core::indicator_menu::Library {
                mark: Some(Indicator::YearlyOpen),
                ..Default::default()
            };
            let m = IndicatorMenuLayout::new(w, h, scale, metrics, &list, &library).unwrap();
            indicator_menu_scene(&m, None, &mut scene);
        }
        render_ppm(
            &g,
            (w, h, scale),
            Palette::of_theme(theme),
            &scene,
            &out.join(format!("{tag}.ppm")),
        );
    }

    let scale = 1.0;
    let (w, h) = (1400, 840);
    let grid = Grid::new(2, 2).unwrap();
    let area = PlotRect {
        x0: 0,
        y0: 0,
        width: w,
        height: h,
    };
    let cells = raster::cells(area, grid, raster::separator_px(scale));
    let mut panes: Vec<Pane> = (0..4_usize)
        .map(|i| {
            let mut p = Pane::new(i as u64 + 1, daily.clone(), None, metrics);
            p.raster = true;
            p.set_indicators(&list);
            p.year_opens = Some(PaneYears {
                con_id: 1,
                revision: 0,
                checked_at: 0,
                opens: daily_opens.clone(),
            });
            for _ in 0..i {
                p.input(Input::Pinch(-0.5), cells[i], scale);
            }
            p
        })
        .collect();
    let extras: Vec<Extras> = panes
        .iter()
        .enumerate()
        .map(|(i, p)| extra(&format!("DEMO {i}"), p))
        .collect();
    let (scene, _) = pane::compose(&mut panes, &cells, area, 1, scale, &extras);
    render_ppm(
        &g,
        (w, h, scale),
        Palette::of_theme(Theme::Standard),
        &scene,
        &out.join("2x2.ppm"),
    );
    println!("YO-Bilder unter {}", out.display());
}

/// P1-Bildprüfung: Live-Preislinie + Preis-Badge + Countdown, Log-Skala,
/// Gitterlinien, ETH-Tönung, „Zum Ende“-Button sowie 2×2-Raster mit
/// synchronisiertem Fadenkreuz und erweitertem Layout-Popover.
/// `cargo test -p kerzen-watch -- --ignored --nocapture snapshot_p1`
#[test]
#[ignore = "von Hand: legt Bilder unter captures/p1/ ab"]
fn snapshot_p1() {
    use kw_core::raster::{self, Grid};
    use kw_core::{
        Bar, BarSize, GridSync, InstrumentKind, LayoutPopoverHit, LayoutPopoverLayout, PlotRect,
        Settings, SettingsLayout, Theme, TopBarLayout, TopBarState, layout_popover_scene,
        settings_scene, topbar_scene,
    };

    use crate::pane::{self, Extras, Pane};

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("captures/p1");
    std::fs::create_dir_all(&out).unwrap();
    let g = Headless::new().expect("Grafikadapter");
    let metrics = kw_render::metrics();

    // Künstliche US-Aktie (5m, US/Eastern) über Vorbörse (08:00), RTH (09:30–16:00)
    // und Nachbörse (bis 17:30), mit kräftiger Bewegung für sichtbare Log-Skala.
    let tz = kw_core::tz::exchange_zone("US/Eastern").unwrap();
    let start: i64 = "2026-12-08T13:00:00Z"
        .parse::<jiff::Timestamp>()
        .unwrap()
        .as_second();
    let mut bars = Vec::new();
    let mut price = 80.0_f64;
    for k in 0..120 {
        let open = price;
        let drift = if k < 40 {
            1.008
        } else if k < 80 {
            0.996
        } else {
            1.012
        };
        let close = (open * drift).max(10.0);
        let high = open.max(close) * 1.005;
        let low = open.min(close) * 0.995;
        bars.push(Bar {
            time: start + k * 300,
            open,
            high,
            low,
            close,
            volume: 10_000.0 + (k as f64 * 137.0) % 8000.0,
        });
        price = close;
    }
    let eth_chart = Chart {
        title: "kerzen-watch – DEMO 5m".into(),
        bars,
        min_tick: 0.01,
        time_zone: tz,
        bar_size: BarSize::M5,
        kind: InstrumentKind::Stock,
    };

    // 1) 1×1 Standard & OLED-Schwarz: Log ein, Grid ein, ETH-Tönung, Live-Preislinie + Countdown.
    for (tag, theme, open_settings) in [
        ("1x1-standard-log-eth-countdown", Theme::Standard, false),
        ("1x1-black-settings", Theme::Black, true),
    ] {
        let (lw, lh, scale) = (1280.0, 760.0, 2.0);
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let top_state = TopBarState {
            symbol: "DEMO",
            search_text: None,
            search_invalid: false,
            bar_size: Some(BarSize::M5),
            extended_hours: true,
            grid: Grid::ONE,
            layout_open: false,
            same_size: false,
            list_open: false,
            settings_open: open_settings,
            can_switch: true,
            indicators_open: false,
            chart_style: kw_core::ChartStyle::Candles,
            chart_style_open: false,
            continuous: None,
        };
        let topbar = TopBarLayout::new(w, h, scale, metrics, &top_state).unwrap();
        let area = PlotRect {
            x0: 0,
            y0: topbar.height as i32,
            width: w,
            height: h - topbar.height as u32,
        };
        let cells = raster::cells(area, Grid::ONE, raster::separator_px(scale));
        let mut p = Pane::new(1, eth_chart.clone(), None, metrics);
        p.set_log_scale(cells[0], scale, true);
        let extras = vec![Extras {
            name: Some("DEMO · 5m · ETH".into()),
            show_log: true,
            show_grid: true,
            extended_hours: true,
            show_last_price: true,
            countdown: Some("03:42".into()),
            show_jump: true,
            ..Extras::default()
        }];
        let mut panes = vec![p];
        let (mut scene, _) = pane::compose(&mut panes, &cells, area, 0, scale, &extras);
        topbar_scene(&topbar, &top_state, None, &mut scene);
        if open_settings {
            let s = Settings {
                theme,
                weekend: true,
                extended_hours: true,
                grid: true,
                session_breaks: true,
                key_levels: true,
                positions: true,
                alert_sound: true,
                ..Settings::default()
            };
            let menu = SettingsLayout::new(w, h, scale, metrics, &s).unwrap();
            settings_scene(&menu, &mut scene);
        }
        render_ppm(
            &g,
            (w, h, scale),
            Palette::of_theme(theme),
            &scene,
            &out.join(format!("{tag}.ppm")),
        );
    }

    // 2) Nach links gescrollt + manuelle Preisskala → „»“-Button + geteilte „Log | Auto“-Ecke.
    {
        let (lw, lh, scale) = (1280.0, 760.0, 2.0);
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let top_state = TopBarState {
            symbol: "DEMO",
            search_text: None,
            search_invalid: false,
            bar_size: Some(BarSize::M5),
            extended_hours: false,
            grid: Grid::ONE,
            layout_open: false,
            same_size: false,
            list_open: false,
            settings_open: false,
            can_switch: true,
            indicators_open: false,
            chart_style: kw_core::ChartStyle::Candles,
            chart_style_open: false,
            continuous: None,
        };
        let topbar = TopBarLayout::new(w, h, scale, metrics, &top_state).unwrap();
        let area = PlotRect {
            x0: 0,
            y0: topbar.height as i32,
            width: w,
            height: h - topbar.height as u32,
        };
        let cells = raster::cells(area, Grid::ONE, raster::separator_px(scale));
        let mut p = Pane::new(1, eth_chart.clone(), None, metrics);
        let _ = p.view(cells[0], scale);
        p.nav.pan_px(&p.chart.bars, 900.0);
        let lay = p.layout(cells[0], scale);
        let axis_x = f64::from(lay.plot.width) + 20.0;
        p.input(
            Input::CursorMoved {
                x: axis_x,
                y: 200.0,
            },
            cells[0],
            scale,
        );
        p.input(Input::Press, cells[0], scale);
        p.input(
            Input::CursorMoved {
                x: axis_x,
                y: 420.0,
            },
            cells[0],
            scale,
        );
        p.input(Input::Release, cells[0], scale);
        p.input(Input::CursorLeft, cells[0], scale);
        let extras = vec![Extras {
            name: Some("DEMO · 5m".into()),
            show_log: true,
            show_grid: true,
            show_last_price: true,
            show_jump: true,
            jump_hover: true,
            ..Extras::default()
        }];
        let mut panes = vec![p];
        let (mut scene, _) = pane::compose(&mut panes, &cells, area, 0, scale, &extras);
        topbar_scene(&topbar, &top_state, None, &mut scene);
        render_ppm(
            &g,
            (w, h, scale),
            Palette::default(),
            &scene,
            &out.join("1x1-scrolled-jump-and-log-auto.ppm"),
        );
    }

    // 3) 2×2 Raster mit synchronisiertem Fadenkreuz + erweitertem Layout-Popover.
    {
        let (lw, lh, scale) = (1400.0, 840.0, 2.0);
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let grid = Grid::new(2, 2).unwrap();
        let top_state = TopBarState {
            symbol: "DEMO",
            search_text: None,
            search_invalid: false,
            bar_size: Some(BarSize::M5),
            extended_hours: true,
            grid,
            layout_open: true,
            same_size: false,
            list_open: false,
            settings_open: false,
            can_switch: true,
            indicators_open: false,
            chart_style: kw_core::ChartStyle::Candles,
            chart_style_open: false,
            continuous: None,
        };
        let topbar = TopBarLayout::new(w, h, scale, metrics, &top_state).unwrap();
        let area = PlotRect {
            x0: 0,
            y0: topbar.height as i32,
            width: w,
            height: h - topbar.height as u32,
        };
        let cells = raster::cells(area, grid, raster::separator_px(scale));
        let mut panes: Vec<Pane> = (0..4)
            .map(|i| {
                let mut p = Pane::new(i as u64 + 1, eth_chart.clone(), None, metrics);
                p.raster = true;
                if i == 2 {
                    p.set_log_scale(cells[i], scale, true);
                }
                let _ = p.view(cells[i], scale);
                p
            })
            .collect();
        // Maus in Zelle 0 auf einer Kerze der regulären Sitzung →
        // synchronisiertes Fadenkreuz in Zellen 1–3 (deren Kontext kennt ohne
        // Live-Abo keine Vor-/Nachbörse; eine Kerze nach 16:00 träfe dort nichts).
        let layout0 = panes[0].layout(cells[0], scale);
        panes[0].input(
            Input::CursorMoved {
                x: f64::from(layout0.plot.width) * 0.5,
                y: f64::from(layout0.plot.height) * 0.45,
            },
            cells[0],
            scale,
        );
        let sync_t = panes[0].sync_time_at(cells[0], scale);
        let names = [
            "DEMO · 5m · ETH",
            "DEMO · 15m",
            "DEMO · 1h (Log)",
            "DEMO · 1D",
        ];
        let extras: Vec<Extras> = (0..4)
            .map(|i| Extras {
                name: Some(names[i].into()),
                show_log: true,
                show_grid: true,
                extended_hours: i == 0,
                show_last_price: true,
                countdown: (i == 0).then(|| "01:15".into()),
                show_jump: true,
                sync_time: (i != 0).then_some(sync_t).flatten(),
                ..Extras::default()
            })
            .collect();
        let (mut scene, _) = pane::compose(&mut panes, &cells, area, 0, scale, &extras);
        topbar_scene(&topbar, &top_state, None, &mut scene);
        let pop = LayoutPopoverLayout::new(topbar.layout_box.unwrap(), w, h, scale, metrics, true)
            .unwrap();
        layout_popover_scene(
            &pop,
            grid,
            GridSync {
                size: false,
                symbol: true,
                crosshair: true,
            },
            Some(LayoutPopoverHit::SyncCrosshair),
            &mut scene,
        );
        render_ppm(
            &g,
            (w, h, scale),
            Palette::default(),
            &scene,
            &out.join("2x2-sync-crosshair-popover.ppm"),
        );
    }
    println!("P1-Snapshots unter {}", out.display());
}

/// P2 Paket A („Profi-Alltag & Alarme“): Sitzungsgrenzen, Vortages-/Pre-Market-Levels
/// (Vortag und Vorbörse), Preis-Alarm-Linie, Rechtsklick-Kontextmenü,
/// In-App-Alarm-Toast und erweitertes Einstellungsmenü (Dunkel & OLED-Schwarz).
#[test]
#[ignore]
fn snapshot_p2a() {
    use kw_core::context_menu::{
        EXTENDED_HOURS_LABEL, GRID_LABEL, KEY_LEVELS_LABEL, LOG_SCALE_LABEL, SESSION_BREAKS_LABEL,
    };
    use kw_core::raster::Grid;
    use kw_core::{
        Alert, AlertCondition, AlertTarget, AlertToastLayout, Bar, BarSize, ContextAction,
        ContextEntry, ContextMenuLayout, InstrumentKind, PlotRect, Settings, SettingsLayout, Theme,
        TopBarLayout, TopBarState, alert_lines, alert_toast_scene, context_menu_scene, raster,
        settings_scene, topbar_scene,
    };

    use crate::pane::{self, Extras, Pane};

    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../captures/p2a");
    std::fs::create_dir_all(&out).unwrap();
    let g = Headless::new().expect("Grafikadapter");
    let metrics = kw_render::metrics();
    let tz = kw_core::tz::exchange_zone("America/New_York").unwrap();

    // Zwei Handelstage US-Aktie 5m mit ETH: Vortag (RTH 09:30–16:00) + Heute (Pre-Market 04:00–09:30 + RTH 09:30–12:00).
    let mut bars = Vec::new();
    let day1_open = "2026-12-07T14:30:00Z"
        .parse::<jiff::Timestamp>()
        .unwrap()
        .as_second();
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    for i in 0..78 {
        let t = day1_open + i * 300;
        let phase = i as f64 / 77.0;
        let base = 502.0 + (phase * std::f64::consts::PI).sin() * 5.2 - phase * 1.4;
        bars.push(Bar {
            time: t,
            open: r2(base - 0.25),
            high: r2(base + 0.95),
            low: r2(base - 0.85),
            close: r2(base + 0.15),
            volume: 2200.0 + (i % 7) as f64 * 450.0,
        });
    }
    let day2_pre = "2026-12-08T09:00:00Z"
        .parse::<jiff::Timestamp>()
        .unwrap()
        .as_second();
    for i in 0..96 {
        let t = day2_pre + i * 300;
        let phase = i as f64 / 95.0;
        let base = 501.0 + (phase * 5.2).sin() * 4.5 + phase * 3.8;
        bars.push(Bar {
            time: t,
            open: r2(base - 0.2),
            high: r2(base + 0.85),
            low: r2(base - 0.75),
            close: r2(base + 0.25),
            volume: if i < 66 { 600.0 } else { 2600.0 } + (i % 5) as f64 * 350.0,
        });
    }
    let chart = Chart {
        title: "SPY 5m".into(),
        bars,
        min_tick: 0.01,
        time_zone: tz,
        bar_size: BarSize::M5,
        kind: InstrumentKind::Stock,
    };

    // 1) Dunkel: Sitzungsgrenzen + Kursmarken von Vortag und Vorbörse + Preis-Alarm + Kontextmenü + Alarm-Toast.
    {
        let (lw, lh, scale) = (1320.0, 780.0, 2.0);
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let top_state = TopBarState {
            symbol: "SPY",
            search_text: None,
            search_invalid: false,
            bar_size: Some(BarSize::M5),
            extended_hours: true,
            grid: Grid::ONE,
            layout_open: false,
            same_size: false,
            list_open: false,
            settings_open: false,
            can_switch: true,
            indicators_open: false,
            chart_style: kw_core::ChartStyle::Candles,
            chart_style_open: false,
            continuous: None,
        };
        let topbar = TopBarLayout::new(w, h, scale, metrics, &top_state).unwrap();
        let area = PlotRect {
            x0: 0,
            y0: topbar.height as i32,
            width: w,
            height: h - topbar.height as u32,
        };
        let cells = raster::cells(area, Grid::ONE, raster::separator_px(scale));
        let p = Pane::new(1, chart.clone(), None, metrics);
        let mut lines = kw_core::key_levels(
            &p.chart.bars,
            BarSize::M5,
            InstrumentKind::Stock,
            &p.chart.time_zone,
            true,
            None,
            None,
        );
        let alerts = vec![Alert {
            id: 1,
            symbol: "SPY".into(),
            target: AlertTarget::Price(506.25),
            condition: AlertCondition::CrossingUp,
            repeat: false,
            weekend: true,
            enabled: true,
            note: "Ausbruch".into(),
            last_triggered: None,
        }];
        lines.extend(alert_lines(&alerts, "SPY", &[], 0, &[]));
        let extras = vec![Extras {
            name: Some("SPY · 5m · ETH".into()),
            lines,
            show_log: true,
            show_grid: true,
            show_session_breaks: true,
            extended_hours: true,
            show_last_price: true,
            countdown: Some("02:18".into()),
            show_jump: true,
            ..Extras::default()
        }];
        let mut panes = vec![p];
        let (mut scene, _) = pane::compose(&mut panes, &cells, area, 0, scale, &extras);
        topbar_scene(&topbar, &top_state, None, &mut scene);
        let entries = vec![
            ContextEntry::command(
                "Alarm bei 505.50 anlegen (Alt+A)",
                ContextAction::AddPriceAlert(505.5),
            ),
            ContextEntry::command(
                "Horizontale Linie bei 505.50",
                ContextAction::AddHorizontalLine(505.5),
            ),
            ContextEntry::Separator,
            ContextEntry::toggle(LOG_SCALE_LABEL, false, ContextAction::ToggleLogScale),
            ContextEntry::toggle(
                EXTENDED_HOURS_LABEL,
                true,
                ContextAction::ToggleExtendedHours,
            ),
            ContextEntry::toggle(GRID_LABEL, true, ContextAction::ToggleGrid),
            ContextEntry::toggle(
                SESSION_BREAKS_LABEL,
                true,
                ContextAction::ToggleSessionBreaks,
            ),
            ContextEntry::toggle(KEY_LEVELS_LABEL, true, ContextAction::ToggleKeyLevels),
            ContextEntry::Separator,
            ContextEntry::command(
                "Alle Alarme löschen (1)",
                ContextAction::AskClearSymbolAlerts,
            ),
        ];
        let ctx = ContextMenuLayout::new((820.0, 420.0), w, h, scale, metrics, &entries).unwrap();
        context_menu_scene(&ctx, Some(0), &mut scene);
        let toast = AlertToastLayout::new(
            topbar.height,
            pane::toast_right_edge(&panes, &cells, scale).unwrap_or(i64::from(w)),
            w,
            h,
            scale,
            metrics,
            "Alarm SPY ▲ 506.30 (Ziel 506.25)",
            1,
        )
        .unwrap();
        alert_toast_scene(&toast, &mut scene);
        render_ppm(
            &g,
            (w, h, scale),
            Palette::default(),
            &scene,
            &out.join("p2a-dark-levels-menu-toast.ppm"),
        );
    }

    // 2) OLED-Schwarz: Erweitertes Einstellungsmenü mit allen 6 Optionen.
    {
        let (lw, lh, scale) = (1200.0, 720.0, 2.0);
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let top_state = TopBarState {
            symbol: "SPY",
            search_text: None,
            search_invalid: false,
            bar_size: Some(BarSize::M5),
            extended_hours: true,
            grid: Grid::ONE,
            layout_open: false,
            same_size: false,
            list_open: false,
            settings_open: true,
            can_switch: true,
            indicators_open: false,
            chart_style: kw_core::ChartStyle::Candles,
            chart_style_open: false,
            continuous: None,
        };
        let topbar = TopBarLayout::new(w, h, scale, metrics, &top_state).unwrap();
        let area = PlotRect {
            x0: 0,
            y0: topbar.height as i32,
            width: w,
            height: h - topbar.height as u32,
        };
        let cells = raster::cells(area, Grid::ONE, raster::separator_px(scale));
        let p = Pane::new(1, chart, None, metrics);
        let extras = vec![Extras {
            name: Some("SPY · 5m · ETH".into()),
            show_log: true,
            show_grid: true,
            show_session_breaks: true,
            extended_hours: true,
            show_last_price: true,
            ..Extras::default()
        }];
        let mut panes = vec![p];
        let (mut scene, _) = pane::compose(&mut panes, &cells, area, 0, scale, &extras);
        topbar_scene(&topbar, &top_state, None, &mut scene);
        let s = Settings {
            theme: Theme::Black,
            weekend: true,
            extended_hours: true,
            grid: true,
            session_breaks: true,
            key_levels: true,
            positions: true,
            alert_sound: true,
            ..Settings::default()
        };
        let menu = SettingsLayout::new(w, h, scale, metrics, &s).unwrap();
        settings_scene(&menu, &mut scene);
        render_ppm(
            &g,
            (w, h, scale),
            Palette::of_theme(Theme::Black),
            &scene,
            &out.join("p2a-black-settings.ppm"),
        );
    }
    println!("P2A-Snapshots unter {}", out.display());
}

/// Kennzahlen der Optionen im Chart (Funktion „Options-Vorteil“) auf einer
/// erfundenen Tagesreihe: Positionslinien mit Delta, Abstand in
/// Standardabweichungen und GuV, erwartete Bewegung bis zu den zwei
/// nächsten Verfällen, Verfallsmarken und Auszahlungsprofil an der
/// Preisachse. `cargo test -p kerzen-watch -- --ignored snapshot_optionen`
/// legt Bilder unter `captures/optionen/` ab. Keine echten Positionen.
#[test]
#[ignore = "von Hand: legt Bilder unter captures/optionen/ ab"]
fn snapshot_optionen() {
    use std::collections::HashMap;

    use kw_core::holdings::{Holding, HoldingKind, OptionTerms, Right, position_lines_with};
    use kw_core::{
        Bar, BarContext, BarSize, Decor, Instrument, InstrumentKind, OptionGreeks, PriceFormat,
        expected_move_lines, option_decor, option_overlay, plain_lines,
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("captures/optionen");
    std::fs::create_dir_all(&out).unwrap();
    let g = Headless::new().expect("Grafikadapter");
    let zone = kw_core::tz::exchange_zone("US/Eastern").unwrap();
    let today = jiff::civil::date(2026, 12, 8);
    // 120 Handelstage bis heute, ruhige Wellen um 580.
    let mut days = Vec::new();
    let mut d = today;
    while days.len() < 120 {
        if d.weekday().to_monday_one_offset() <= 5 {
            days.push(d);
        }
        d = d.yesterday().unwrap();
    }
    days.reverse();
    let bars: Vec<Bar> = days
        .iter()
        .enumerate()
        .map(|(i, day)| {
            let t = i as f64;
            let base = 560.0 + 0.2 * t + 9.0 * (t / 9.0).sin() + 3.0 * (t / 2.3).cos();
            let cent = |v: f64| (v * 100.0).round() / 100.0;
            let open = cent(base - 1.5 * (t / 1.7).sin());
            let close = cent(base + 1.5 * (t / 1.3).cos());
            Bar {
                time: day
                    .to_zoned_datetime(zone.clone())
                    .unwrap()
                    .timestamp()
                    .as_second(),
                open,
                high: cent(open.max(close) + 2.0 + (t / 3.1).sin().abs() * 2.0),
                low: cent(open.min(close) - 2.0 - (t / 2.7).cos().abs() * 2.0),
                close,
                volume: 1.0e6,
            }
        })
        .collect();
    let last = bars.last().unwrap().close;
    let chart = Chart {
        title: "DEMO".into(),
        bars: bars.clone(),
        min_tick: 0.01,
        time_zone: zone.clone(),
        bar_size: BarSize::D1,
        kind: InstrumentKind::Stock,
    };
    let instrument = Instrument {
        con_id: 1,
        kind: InstrumentKind::Stock,
        symbol: "DEMO".into(),
        local_symbol: "DEMO".into(),
        exchange: "SMART".into(),
        primary_exchange: None,
        trading_class: "DEMO".into(),
        currency: "USD".into(),
        multiplier: None,
        min_tick: 0.01,
        time_zone: "US/Eastern".into(),
        contract_month: None,
        last_trade_date: None,
        liquid_hours: None,
        trading_hours: None,
    };
    let near = jiff::civil::date(2026, 12, 18);
    let far = jiff::civil::date(2027, 1, 15);
    let option = |con_id, right, strike: f64, expiry, quantity, avg_cost| Holding {
        currency: "USD".into(),
        trading_class: Some("DEMO".into()),
        con_id,
        kind: HoldingKind::Option,
        symbol: "DEMO".into(),
        quantity,
        avg_cost,
        multiplier: 100.0,
        option: Some(OptionTerms {
            right,
            strike: strike.round(),
            expiry,
        }),
        underlying: Some(1),
        exchange: Some("SMART".into()),
    };
    let holdings = vec![
        option(11, Right::Put, last * 0.95, near, -2.0, 310.0),
        option(12, Right::Call, last * 1.04, far, 1.0, 820.0),
        option(13, Right::Call, last * 1.08, far, -1.0, 390.0),
    ];
    let greek = |con_id, iv, delta, bid, ask| OptionGreeks {
        con_id,
        implied_vol: Some(iv),
        delta: Some(delta),
        bid: Some(bid),
        ask: Some(ask),
        ..OptionGreeks::default()
    };
    let greeks: HashMap<i64, OptionGreeks> = [
        greek(11, 0.21, -0.18, 1.85, 2.05),
        greek(12, 0.19, 0.41, 9.6, 10.0),
        greek(13, 0.18, 0.22, 4.1, 4.4),
    ]
    .into_iter()
    .map(|g| (g.con_id, g))
    .collect();

    let format = PriceFormat::Decimal(2);
    let ctx = BarContext {
        bar_size: BarSize::D1,
        kind: InstrumentKind::Stock,
        currency: "USD",
        zone: &zone,
        extended_hours: false,
        weekend_from: None,
        weekend_end: None,
        hours: None,
    };
    // `plain`: im Raster, ohne verzögerte Bänder (wie `Pane::position_lines`).
    let decorated = |held: &[Holding], plain: bool| {
        let mut lines = position_lines_with(&instrument, held, Some(last), today, format, &greeks);
        let overlay = option_overlay(&instrument, held, &greeks, Some(last), today);
        lines.extend(expected_move_lines(&overlay, format, plain));
        (lines, option_decor(&overlay, &bars, &ctx, None, today))
    };
    // Alle drei Positionen: zwei Verfälle, deshalb ohne Auszahlungsprofil.
    let (all_lines, all_options) = decorated(&holdings, false);
    assert_eq!(all_options.expiries.len(), 2, "{:?}", all_options.expiries);
    assert!(all_options.legs.is_empty());
    let (grid_lines, _) = decorated(&holdings, true);
    // Nur der Put: ein Verfall, mit Profil.
    let (put_lines, put_options) = decorated(&holdings[..1], false);
    assert!(!put_options.legs.is_empty());

    let axes = Axes::new(&chart, kw_render::metrics());
    for (name, w, h, theme, plain, lines, options) in [
        (
            "tag",
            2400u32,
            1400u32,
            kw_core::Theme::Standard,
            false,
            &all_lines,
            &all_options,
        ),
        (
            "tag-schwarz",
            2400,
            1400,
            kw_core::Theme::Black,
            false,
            &all_lines,
            &all_options,
        ),
        (
            "raster",
            1200,
            800,
            kw_core::Theme::Standard,
            true,
            &grid_lines,
            &all_options,
        ),
        (
            "profil",
            2400,
            1400,
            kw_core::Theme::Standard,
            false,
            &put_lines,
            &put_options,
        ),
    ] {
        let scale = 2.0;
        let layout = axes.layout(w, h, scale);
        let mut nav = Navigator::new(chart.min_tick);
        nav.layout(&bars, layout.plot, scale);
        // Platz rechts für die Verfälle der nächsten Wochen.
        nav.pan_px(&bars, -f64::from(layout.plot.width) * 0.3);
        let view = nav.layout(&bars, layout.plot, scale);
        let mut shown = lines.clone();
        if plain {
            plain_lines(&mut shown);
        }
        let decor = Decor {
            lines: &shown,
            options: Some(options),
            ..axes.decor()
        };
        let cursor = (
            f64::from(layout.plot.width) * 0.45,
            f64::from(layout.plot.height) * 0.35,
        );
        let scene = chart_scene(&bars, &view, &layout, decor, Some(cursor));
        let mut r = Renderer::new(&g.device, &g.queue, TARGET_FORMAT, Palette::of_theme(theme));
        r.prepare(&g.device, &g.queue, w, h, scale, &scene).unwrap();
        let target = Offscreen::new(&g.device, w, h, TARGET_FORMAT);
        let mut encoder = g
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        r.render(&mut encoder, target.view()).unwrap();
        let image = target.read(&g.device, &g.queue, encoder).unwrap();
        write_ppm(&out.join(format!("vorteil-{name}.ppm")), &image);
    }

    // Schalter „Positionen“: dieselbe Reihe mit Levels, einem Alarm und
    // einer eigenen Linie (Zeichnung), einmal mit dem Put samt Kennzahlen,
    // erwarteter Bewegung, Verfallsmarke und Profil, einmal ohne (so wie
    // `app::redraw::pane_lines` die Zelle bei aus füllt), dazu ohne
    // Positionen mit offenem Menü der Einstellungen und mit dem
    // Kontextmenü, jeweils mit ausgeschaltetem Positionsschalter.
    {
        use kw_core::{
            Alert, AlertCondition, AlertTarget, ContextAction, ContextEntry, ContextMenuLayout,
            Drawing, DrawingColor, DrawingLayer, DrawingShape, LineStyle, Settings, SettingsLayout,
            StrokeWidth, alert_lines, context_menu_scene, key_levels, settings_scene,
        };
        let metrics = kw_render::metrics();
        let levels = key_levels(
            &bars,
            BarSize::D1,
            InstrumentKind::Stock,
            &zone,
            false,
            None,
            None,
        );
        let alert = Alert {
            id: 1,
            symbol: "DEMO".into(),
            target: AlertTarget::Price((last * 1.03 * 100.0).round() / 100.0),
            condition: AlertCondition::CrossingUp,
            repeat: false,
            weekend: true,
            enabled: true,
            note: "Ausbruch".into(),
            last_triggered: None,
        };
        let alarms = alert_lines(&[alert], "DEMO", &[], 0, &[]);
        let own = [Drawing {
            id: 1,
            shape: DrawingShape::HorizontalLine {
                price: (last * 0.975 * 100.0).round() / 100.0,
            },
            color: DrawingColor::Blue,
            style: LineStyle::Solid,
            width: StrokeWidth::default(),
        }];
        let layer = DrawingLayer {
            bar_seconds: BarSize::D1.seconds(),
            weekend: None,
            drawings: &own,
            draft: None,
            selected: None,
            hovered: None,
            measure: None,
            magnet_snap: None,
            hidden: false,
        };
        let (w, h, scale) = (2400u32, 1400u32, 2.0);
        for (name, positions, menu) in [
            ("positionen-an", true, None),
            ("positionen-aus", false, None),
            ("positionen-aus-menue", false, Some(false)),
            ("positionen-aus-kontext", false, Some(true)),
        ] {
            let (mut lines, options) = if positions {
                (put_lines.clone(), Some(&put_options))
            } else {
                (Vec::new(), None)
            };
            lines.extend(levels.iter().cloned());
            lines.extend(alarms.iter().cloned());
            let layout = axes.layout(w, h, scale);
            let mut nav = Navigator::new(chart.min_tick);
            nav.layout(&bars, layout.plot, scale);
            nav.pan_px(&bars, -f64::from(layout.plot.width) * 0.3);
            let view = nav.layout(&bars, layout.plot, scale);
            let decor = Decor {
                lines: &lines,
                options,
                drawings: Some(&layer),
                ..axes.decor()
            };
            let mut scene = chart_scene(&bars, &view, &layout, decor, None);
            let settings = Settings {
                key_levels: true,
                positions,
                ..Settings::default()
            };
            match menu {
                Some(false) => {
                    let m = SettingsLayout::new(w, h, scale, metrics, &settings).unwrap();
                    settings_scene(&m, &mut scene);
                }
                Some(true) => {
                    use kw_core::context_menu as menu;
                    let entries = [
                        ContextEntry::command(
                            "Alarm bei 600.00 anlegen (Alt+A)",
                            ContextAction::AddPriceAlert(600.0),
                        ),
                        ContextEntry::Separator,
                        ContextEntry::toggle(
                            menu::LOG_SCALE_LABEL,
                            false,
                            ContextAction::ToggleLogScale,
                        ),
                        ContextEntry::toggle(menu::GRID_LABEL, true, ContextAction::ToggleGrid),
                        ContextEntry::toggle(
                            menu::SESSION_BREAKS_LABEL,
                            false,
                            ContextAction::ToggleSessionBreaks,
                        ),
                        ContextEntry::toggle(
                            menu::KEY_LEVELS_LABEL,
                            settings.key_levels,
                            ContextAction::ToggleKeyLevels,
                        ),
                        ContextEntry::toggle(
                            kw_core::settings::POSITIONS_LABEL,
                            settings.positions,
                            ContextAction::TogglePositions,
                        ),
                    ];
                    let m = ContextMenuLayout::new(
                        (f64::from(w) * 0.45, f64::from(h) * 0.3),
                        w,
                        h,
                        scale,
                        metrics,
                        &entries,
                    )
                    .unwrap();
                    context_menu_scene(&m, Some(6), &mut scene);
                }
                None => {}
            }
            render_ppm(
                &g,
                (w, h, scale),
                Palette::default(),
                &scene,
                &out.join(format!("{name}.ppm")),
            );
        }
    }
}

/// Darstellung (Charttypen): je Art ein Chart mit Kopfleiste und
/// Fadenkreuz, bei Kerzen mit offenem Menü der Darstellung; Linie und
/// Balken auch weit herausgezoomt (unter 1 px je Kerze); dazu ein Raster
/// 2×2 mit gemischten Arten, hell und schwarz. Nur die künstliche Reihe.
/// `cargo test -p kerzen-watch -- --ignored --nocapture snapshot_darstellung`
/// legt die Bilder unter `captures/darstellung/` ab.
#[test]
#[ignore = "von Hand: legt Bilder unter captures/darstellung/ ab"]
fn snapshot_darstellung() {
    use kw_core::raster::{self, Grid};
    use kw_core::{
        BarSize, ChartStyle, ChartStyleMenuLayout, PlotRect, Theme, TopBarHit, TopBarLayout,
        TopBarState, chart_style_menu_scene, topbar_scene,
    };

    use crate::pane::{self, Extras, Pane};

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("captures/darstellung");
    std::fs::create_dir_all(&out).unwrap();
    let g = Headless::new().expect("Grafikadapter");
    let metrics = kw_render::metrics();
    let base = Chart::synthetic();
    let extra = |name: &str| Extras {
        name: Some(name.into()),
        show_last_price: true,
        ..Extras::default()
    };

    // 1) Je Art ein Chart 1×1 (logisch 1200 × 720 bei Skalierung 2), dazu
    //    ein schmales Fenster (500 logische px): Feld der Darstellung als
    //    Kürzel, die aktive Kerzengröße bleibt.
    let cases = ChartStyle::ALL
        .into_iter()
        .map(|s| (s, 0, s == ChartStyle::Candles, 1200.0))
        .chain([
            (ChartStyle::Line, 6, false, 1200.0),
            (ChartStyle::Bars, 6, false, 1200.0),
            (ChartStyle::HeikinAshi, 0, true, 500.0),
        ]);
    for (style, zoom_out, menu, lw) in cases {
        let (lh, scale) = (720.0, 2.0);
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let top_state = TopBarState {
            symbol: "DEMO",
            search_text: None,
            search_invalid: false,
            bar_size: Some(BarSize::M1),
            extended_hours: false,
            grid: Grid::ONE,
            layout_open: false,
            same_size: false,
            list_open: false,
            settings_open: false,
            can_switch: true,
            indicators_open: false,
            chart_style: style,
            chart_style_open: menu,
            continuous: None,
        };
        let topbar = TopBarLayout::new(w, h, scale, metrics, &top_state).unwrap();
        let area = PlotRect {
            x0: 0,
            y0: topbar.height as i32,
            width: w,
            height: h - topbar.height as u32,
        };
        let cells = raster::cells(area, Grid::ONE, raster::separator_px(scale));
        let mut p = Pane::new(1, base.clone(), None, metrics);
        p.set_chart_style(style);
        let layout = p.layout(cells[0], scale);
        let (x, y) = (
            f64::from(layout.plot.width) * 0.62,
            f64::from(layout.plot.height) * 0.45,
        );
        p.input(Input::CursorMoved { x, y }, cells[0], scale);
        for _ in 0..zoom_out {
            p.input(Input::Pinch(-1.0), cells[0], scale);
        }
        let mut panes = vec![p];
        let (mut scene, _) = pane::compose(
            &mut panes,
            &cells,
            area,
            0,
            scale,
            &[extra(&format!("DEMO · 1m · {}", style.label()))],
        );
        topbar_scene(
            &topbar,
            &top_state,
            menu.then_some(TopBarHit::ChartStyle),
            &mut scene,
        );
        if menu {
            let m = ChartStyleMenuLayout::new(
                topbar.chart_style_box.unwrap(),
                w,
                h,
                scale,
                metrics,
                style,
            )
            .unwrap();
            chart_style_menu_scene(&m, Some(ChartStyle::Area), &mut scene);
        }
        let tag = if zoom_out > 0 {
            "-weit"
        } else if lw < 1200.0 {
            "-schmal"
        } else {
            ""
        };
        render_ppm(
            &g,
            (w, h, scale),
            Palette::of_theme(Theme::Standard),
            &scene,
            &out.join(format!("1x1-{}{tag}.ppm", style.word())),
        );
    }

    // 2) Kleinstes gestapeltes Live-Raster 1×2 (398 logische px) mit
    //    getippter Eingabe: Kerzengröße bleibt, ETH und Darstellung
    //    weichen, das Feld zeigt das Ende der Eingabe.
    {
        let (lw, lh, scale) = (398.0, 720.0, 2.0);
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let grid = Grid::new(1, 2).unwrap();
        let top_state = TopBarState {
            symbol: "DEMO",
            search_text: Some("/macd 12 26 9"),
            search_invalid: false,
            bar_size: Some(BarSize::M5),
            extended_hours: false,
            grid,
            layout_open: false,
            same_size: false,
            list_open: false,
            settings_open: false,
            can_switch: true,
            indicators_open: false,
            chart_style: ChartStyle::Line,
            chart_style_open: false,
            continuous: None,
        };
        let topbar = TopBarLayout::new(w, h, scale, metrics, &top_state).unwrap();
        let area = PlotRect {
            x0: 0,
            y0: topbar.height as i32,
            width: w,
            height: h - topbar.height as u32,
        };
        let cells = raster::cells(area, grid, raster::separator_px(scale));
        let styles = [ChartStyle::Line, ChartStyle::Bars];
        let mut panes: Vec<Pane> = styles
            .iter()
            .enumerate()
            .map(|(i, &s)| {
                let mut p = Pane::new(i as u64 + 1, base.clone(), None, metrics);
                p.raster = true;
                p.set_chart_style(s);
                p
            })
            .collect();
        let extras: Vec<Extras> = styles
            .iter()
            .map(|s| extra(&format!("DEMO · {}", s.label())))
            .collect();
        let (mut scene, _) = pane::compose(&mut panes, &cells, area, 0, scale, &extras);
        topbar_scene(&topbar, &top_state, None, &mut scene);
        render_ppm(
            &g,
            (w, h, scale),
            Palette::of_theme(Theme::Standard),
            &scene,
            &out.join("1x2-kleinst-eingabe.ppm"),
        );
    }

    // 3) Raster 2×2 mit gemischten Arten, hell und schwarz.
    for (tag, theme) in [("2x2", Theme::Standard), ("2x2-schwarz", Theme::Black)] {
        let (lw, lh, scale) = (1400.0, 840.0, 1.0);
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let grid = Grid::new(2, 2).unwrap();
        let area = PlotRect {
            x0: 0,
            y0: 0,
            width: w,
            height: h,
        };
        let cells = raster::cells(area, grid, raster::separator_px(scale));
        let styles = [
            ChartStyle::Bars,
            ChartStyle::Line,
            ChartStyle::Area,
            ChartStyle::HeikinAshi,
        ];
        let mut panes: Vec<Pane> = styles
            .iter()
            .enumerate()
            .map(|(i, &s)| {
                let mut p = Pane::new(i as u64 + 1, base.clone(), None, metrics);
                p.raster = true;
                p.set_chart_style(s);
                p
            })
            .collect();
        let extras: Vec<Extras> = styles
            .iter()
            .map(|s| extra(&format!("DEMO · {}", s.label())))
            .collect();
        let (scene, _) = pane::compose(&mut panes, &cells, area, 3, scale, &extras);
        render_ppm(
            &g,
            (w, h, scale),
            Palette::of_theme(theme),
            &scene,
            &out.join(format!("{tag}.ppm")),
        );
    }
}

/// Durchgehende Futures: erfundene fortlaufende Reihe `ES fortl.` in 1h mit
/// drei Rolls (der erste, nach M6 an Kerze 0, ohne verglichene Kerze:
/// `compared_at` leer, daher „Roll M6 ?“; die beiden späteren nach U6 und
/// Z6 mit verglichener Kerze und Abstand), über den
/// Weg der App: Ereignisse des Workers in [`crate::live::Live`], Marken aus
/// [`crate::live::Live::rolls`]. 1×1 mit Kopfleiste (Schalter „fortl.“ an)
/// und Fadenkreuz, dazu ein Raster 2×1 mit einer Zelle im Kontrakt, hell
/// und schwarz, und ein schmales Fenster, in dem der Schalter weicht.
/// `cargo test -p kerzen-watch -- --ignored --nocapture snapshot_futures`
/// legt die Bilder unter `captures/futures/` ab. Keine echten Kurse.
#[test]
#[ignore = "von Hand: legt Bilder unter captures/futures/ ab"]
fn snapshot_futures() {
    use kw_core::raster::{self, Grid};
    use kw_core::{
        Bar, BarSize, ChartStyle, ContractTag, Instrument, InstrumentKind, PlotRect, RollMark,
        Span, Theme, TopBarHit, TopBarLayout, TopBarState, topbar_scene,
    };
    use kw_ib::cache::SeriesKey;
    use kw_ib::live::Status;
    use kw_ib::select::InstrumentSpec;
    use kw_ib::worker::LiveEvent;

    use crate::live::Live;
    use crate::pane::{self, Extras, Pane};

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("captures/futures");
    std::fs::create_dir_all(&out).unwrap();
    let g = Headless::new().expect("Grafikadapter");
    let metrics = kw_render::metrics();

    // Erfundene Stundenkerzen ab Dienstag 1.9.2026 00:00 UTC, ein Pfad mit
    // festem Zufall. Die Historie endet am Roll ohne Vergleich (Codex R3):
    // Er steht an der ersten Kerze; davor gibt es keine verschobene.
    let start = 1_788_220_800;
    let n = 600;
    let unmatched_at = 0;
    let own_from = 400;
    let mut seed: u64 = 0x5eed_1234;
    let mut rnd = || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        ((seed >> 33) as f64 / f64::from(u32::MAX >> 1)) - 0.5
    };
    let quarter = |p: f64| (p * 4.0).round() / 4.0;
    let mut price = 6480.0;
    let bars: Vec<Bar> = (0..n)
        .map(|i| {
            let open = quarter(price);
            price += rnd() * 9.0;
            let close = quarter(price);
            let high = quarter(open.max(close) + rnd().abs() * 4.0 + 0.25);
            let low = quarter(open.min(close) - rnd().abs() * 4.0 - 0.25);
            Bar {
                time: start + 3600 * i as i64,
                open,
                high,
                low,
                close,
                volume: 20_000.0 + rnd().abs() * 30_000.0,
            }
        })
        .collect();
    let tag = |con_id, name: &str| ContractTag {
        con_id,
        name: name.into(),
    };
    let marks = vec![
        RollMark {
            time: bars[unmatched_at].time,
            from: tag(11, "ESH6"),
            to: tag(12, "ESM6"),
            offset: 0.0,
            compared_at: None,
            shift: 75.25,
        },
        RollMark {
            time: bars[200].time,
            from: tag(12, "ESM6"),
            to: tag(13, "ESU6"),
            offset: 31.5,
            compared_at: Some(bars[199].time),
            shift: 75.25,
        },
        RollMark {
            time: bars[own_from].time,
            from: tag(13, "ESU6"),
            to: tag(14, "ESZ6"),
            offset: 43.75,
            compared_at: Some(bars[own_from - 1].time),
            shift: 43.75,
        },
    ];
    let front = Instrument {
        con_id: 14,
        kind: InstrumentKind::Future,
        symbol: "ES".into(),
        local_symbol: "ESZ6".into(),
        exchange: "CME".into(),
        primary_exchange: None,
        trading_class: "ES".into(),
        currency: "USD".into(),
        multiplier: Some(50.0),
        min_tick: 0.25,
        time_zone: "US/Central".into(),
        contract_month: Some("202612".into()),
        last_trade_date: None,
        liquid_hours: None,
        trading_hours: None,
    };
    // Eine Zelle wie in der App: Ereignisse des Workers in ihr `Live`.
    let cell = |id: u64, continuous: bool| {
        let live = Live::new("ES", BarSize::H1, None)
            .with_request(InstrumentSpec::parse("ES", None), None)
            .with_continuous(continuous);
        let chart = live.empty_chart();
        let mut p = Pane::new(id, chart, Some(live), metrics);
        let key = SeriesKey {
            con_id: front.con_id,
            bar_size: BarSize::H1,
            hours: kw_ib::cache::SeriesHours::Full,
            continuous,
        };
        // Roh nur der aktuelle Kontrakt ab seinem Roll, ohne Verschiebung.
        let shown: Vec<Bar> = if continuous {
            bars.clone()
        } else {
            bars[own_from..].to_vec()
        };
        let span = Span {
            from: shown[0].time,
            to: shown[shown.len() - 1].time,
        };
        let mut events = vec![
            LiveEvent::Instrument(Box::new(front.clone())),
            LiveEvent::Series {
                key,
                own_from: continuous.then_some(bars[own_from].time),
            },
        ];
        if continuous {
            events.push(LiveEvent::Rolls(marks.clone()));
        }
        events.extend([
            LiveEvent::Snapshot {
                session: 1,
                span,
                bars: shown,
                rejected: 0,
                epoch: 0,
            },
            LiveEvent::Status(Status::Live),
        ]);
        for e in events {
            p.live_event(e);
        }
        p
    };
    let extra = |p: &Pane| Extras {
        name: Some(format!("{} · 1h", p.display_name())),
        show_last_price: true,
        show_log: true,
        ..Extras::default()
    };
    let top = |symbol: &'static str, grid: Grid, continuous: Option<bool>| TopBarState {
        symbol,
        search_text: None,
        search_invalid: false,
        bar_size: Some(BarSize::H1),
        extended_hours: false,
        grid,
        layout_open: false,
        same_size: false,
        list_open: true,
        settings_open: false,
        can_switch: true,
        indicators_open: false,
        chart_style: ChartStyle::Candles,
        chart_style_open: false,
        continuous,
    };

    // Herauszoomen, bis alle 600 Kerzen passen.
    const ZOOM_OUT: usize = 5;
    // x der Mitte von Kerze `i` in Koordinaten der Zelle.
    let cross_x = |p: &Pane, i: usize| p.nav.view().unwrap().index_to_x(i as f64 + 0.5);

    // 1) 1×1 mit Kopfleiste, Schalter an und Fadenkreuz kurz hinter dem Roll
    //    ohne Vergleich; dazu das kleinste Fenster (398 logische px).
    for (lw, name) in [(1200.0, "1x1"), (398.0, "1x1-kleinst")] {
        let (lh, scale) = (720.0, 2.0);
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let state = top("ES fortl.", Grid::ONE, Some(true));
        let topbar = TopBarLayout::new(w, h, scale, metrics, &state).unwrap();
        let shown = topbar.hit(0.0, 0.0).is_none()
            && (0..w)
                .step_by(4)
                .any(|x| topbar.hit(f64::from(x), 20.0) == Some(TopBarHit::Continuous));
        println!("{name}: Schalter „fortl.“ in der Leiste: {shown}");
        let area = PlotRect {
            x0: 0,
            y0: topbar.height as i32,
            width: w,
            height: h - topbar.height as u32,
        };
        let cells = raster::cells(area, Grid::ONE, raster::separator_px(scale));
        let mut p = cell(1, true);
        let layout = p.layout(cells[0], scale);
        // Herausgezoomt um die letzte Kerze, bis alle Rolls im Bild sind;
        // das Fadenkreuz kurz hinter dem Roll ohne Vergleich, an dem die
        // Historie beginnt.
        p.input(
            Input::CursorMoved {
                x: f64::from(layout.plot.width) * 0.98,
                y: f64::from(layout.plot.height) * 0.5,
            },
            cells[0],
            scale,
        );
        for _ in 0..ZOOM_OUT {
            p.input(Input::Pinch(-1.0), cells[0], scale);
        }
        let x = cross_x(&p, unmatched_at + 6);
        p.input(
            Input::CursorMoved {
                x,
                y: f64::from(layout.plot.height) * 0.4,
            },
            cells[0],
            scale,
        );
        println!(
            "{name}: {} · Rolls {:?}",
            p.chart.title,
            p.live
                .as_ref()
                .unwrap()
                .rolls()
                .iter()
                .map(kw_core::roll_view::roll_label)
                .collect::<Vec<_>>()
        );
        let extras = [extra(&p)];
        let mut panes = vec![p];
        let (mut scene, _) = pane::compose(&mut panes, &cells, area, 0, scale, &extras);
        topbar_scene(&topbar, &state, Some(TopBarHit::Continuous), &mut scene);
        render_ppm(
            &g,
            (w, h, scale),
            Palette::of_theme(Theme::Standard),
            &scene,
            &out.join(format!("{name}.ppm")),
        );
    }

    // 2) Raster 2×1: links fortlaufend (aktiv), rechts der Kontrakt; hell
    //    und schwarz.
    for (name, theme) in [("2x1", Theme::Standard), ("2x1-schwarz", Theme::Black)] {
        let (lw, lh, scale) = (1400.0, 760.0, 1.0);
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let grid = Grid::new(2, 1).unwrap();
        let state = top("ES fortl.", grid, Some(true));
        let topbar = TopBarLayout::new(w, h, scale, metrics, &state).unwrap();
        let area = PlotRect {
            x0: 0,
            y0: topbar.height as i32,
            width: w,
            height: h - topbar.height as u32,
        };
        let cells = raster::cells(area, grid, raster::separator_px(scale));
        let mut panes = vec![cell(1, true), cell(2, false)];
        // Die rohe Zelle hat nur die 200 Kerzen ab dem letzten Roll: Weit
        // herausgezoomt füllten sie die Breite mit knapp 4 px je Kerze, also
        // Körpern von 1 px ([`kw_core::view::body_width`]); sie bleibt beim
        // Abstand des Starts.
        for ((p, c), zoom) in panes.iter_mut().zip(&cells).zip([ZOOM_OUT, 0]) {
            p.raster = true;
            let layout = p.layout(*c, scale);
            p.input(
                Input::CursorMoved {
                    x: f64::from(layout.plot.width) * 0.98,
                    y: f64::from(layout.plot.height) * 0.5,
                },
                *c,
                scale,
            );
            for _ in 0..zoom {
                p.input(Input::Pinch(-1.0), *c, scale);
            }
            let spacing = p
                .nav
                .view()
                .map_or(0.0, |v| v.index_to_x(1.0) - v.index_to_x(0.0));
            println!("{name} Zelle {}: {spacing:.1} px je Kerze", p.id);
            p.input(Input::CursorLeft, *c, scale);
        }
        let extras: Vec<Extras> = panes.iter().map(extra).collect();
        let (mut scene, _) = pane::compose(&mut panes, &cells, area, 0, scale, &extras);
        topbar_scene(&topbar, &state, None, &mut scene);
        render_ppm(
            &g,
            (w, h, scale),
            Palette::of_theme(theme),
            &scene,
            &out.join(format!("{name}.ppm")),
        );
    }
}

/// Formeln: Verhältnis, Spread unter null, eine wartende Formel und
/// Formelzeilen der Watchlist, über den Weg der App (Ereignisse der Teile
/// in [`crate::pane::Pane::event_from`]).
/// `cargo test -p kerzen-watch -- --ignored --nocapture snapshot_formeln`
#[test]
#[ignore = "von Hand: legt Bilder unter captures/formeln/ ab"]
fn snapshot_formeln() {
    use kw_core::raster::{self, Grid};
    use kw_core::{
        Bar, BarSize, Formula, Instrument, InstrumentKind, PlotRect, SidebarLayout, Span, Theme,
        TopBarLayout, TopBarState, sidebar_scene, topbar_scene,
    };
    use kw_ib::quotes::{Quote, QuoteRow, QuoteStatus};
    use kw_ib::worker::LiveEvent;

    use crate::formula_chart;
    use crate::pane::{self, Extras, Pane};
    use crate::watchlist::{Item, Watchlist};

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("captures/formeln");
    std::fs::create_dir_all(&out).unwrap();
    let g = Headless::new().expect("Grafikadapter");
    let metrics = kw_render::metrics();

    let instrument = |con_id: i64, symbol: &str, future: bool| {
        LiveEvent::Instrument(Box::new(Instrument {
            con_id,
            kind: if future {
                InstrumentKind::Future
            } else {
                InstrumentKind::Stock
            },
            symbol: symbol.into(),
            local_symbol: if future {
                format!("{symbol}Z6")
            } else {
                symbol.into()
            },
            exchange: if future { "CME" } else { "SMART" }.into(),
            primary_exchange: None,
            trading_class: symbol.into(),
            currency: "USD".into(),
            multiplier: future.then_some(50.0),
            min_tick: if future { 0.25 } else { 0.01 },
            time_zone: if future { "US/Central" } else { "US/Eastern" }.into(),
            contract_month: future.then(|| "202612".into()),
            last_trade_date: None,
            liquid_hours: None,
            trading_hours: None,
        }))
    };
    // Kerzen ab Montag, 7.12.2026 14:30 UTC, Wellen um `base`.
    let t0 = 1_796_653_800;
    let series = |n: i64, step: i64, base: f64, amp: f64, period: f64, tick: f64| {
        let snap = |v: f64| (v / tick).round() * tick;
        (0..n)
            .map(|i| {
                let t = i as f64;
                let mid = base + amp * (t / period).sin() + amp * 0.3 * (t / 3.7).cos();
                let open = snap(mid - amp * 0.05 * (t / 1.9).sin());
                let close = snap(mid + amp * 0.05 * (t / 1.3).cos());
                Bar {
                    time: t0 + step * i,
                    open,
                    high: snap(open.max(close) + amp * 0.04),
                    low: snap(open.min(close) - amp * 0.04),
                    close,
                    volume: 1000.0,
                }
            })
            .collect::<Vec<Bar>>()
    };
    let snapshot = |bars: Vec<Bar>| LiveEvent::Snapshot {
        session: 1,
        span: Span {
            from: bars.first().map_or(t0, |b| b.time),
            to: bars.last().map_or(t0, |b| b.time + 300),
        },
        bars,
        rejected: 0,
        epoch: 0,
    };
    let live = || LiveEvent::Status(kw_ib::live::Status::Live);
    let formula_pane = |text: &str, bar_size: BarSize, first_id: u64| {
        let f = formula_chart::offline(Formula::parse(text).unwrap(), bar_size, first_id);
        let mut p = Pane::new(first_id, f.empty_chart(), None, metrics);
        p.formula = Some(f);
        p
    };

    // SPY/QQQ in 5 Minuten, QQQ mit 20 Kerzen später beginnend.
    let ratio = || {
        let mut p = formula_pane("SPY/QQQ", BarSize::M5, 10);
        p.event_from(10, instrument(1, "SPY", false));
        p.event_from(10, snapshot(series(240, 300, 600.0, 6.0, 23.0, 0.01)));
        p.event_from(10, live());
        p.event_from(11, instrument(2, "QQQ", false));
        let qqq: Vec<Bar> = series(240, 300, 520.0, 9.0, 31.0, 0.01)
            .into_iter()
            .skip(20)
            .collect();
        p.event_from(11, snapshot(qqq));
        p.event_from(11, live());
        p
    };
    // ES-NQ in einer Stunde: dauerhaft unter null.
    let spread = || {
        let mut p = formula_pane("ES-NQ", BarSize::H1, 20);
        p.event_from(20, instrument(3, "ES", true));
        p.event_from(20, snapshot(series(160, 3600, 6000.0, 60.0, 17.0, 0.25)));
        p.event_from(20, live());
        p.event_from(21, instrument(4, "NQ", true));
        p.event_from(21, snapshot(series(160, 3600, 21000.0, 220.0, 13.0, 0.25)));
        p.event_from(21, live());
        p
    };
    // Eine Formel, deren zweiter Ticker noch lädt.
    let waiting = || {
        let mut p = formula_pane("(AAPL+MSFT)/2", BarSize::M5, 30);
        p.event_from(30, instrument(5, "AAPL", false));
        p.event_from(30, snapshot(series(120, 300, 230.0, 3.0, 11.0, 0.01)));
        p.event_from(30, live());
        p
    };
    let r = ratio();
    let s = spread();
    let w = waiting();
    println!(
        "SPY/QQQ: {} Kerzen, letzter Schluss {:.4}, Tick {}; ES-NQ: {} Kerzen, letzter Schluss {:.2}, \
         Tick {}, Log {}; wartend: {} Kerzen, Zustand {:?}",
        r.chart.bars.len(),
        r.chart.bars.last().unwrap().close,
        r.chart.min_tick,
        s.chart.bars.len(),
        s.chart.bars.last().unwrap().close,
        s.chart.min_tick,
        s.log_scale(),
        w.chart.bars.len(),
        w.overlay_text(),
    );
    assert_eq!(r.chart.bars.len(), 220, "nur gemeinsame Kerzen");
    assert!(s.chart.bars.iter().all(|b| b.close < 0.0));
    assert!(w.chart.bars.is_empty() && w.overlay_text().is_some());

    let top_state = |symbol: &'static str, bar_size| TopBarState {
        symbol,
        search_text: None,
        search_invalid: false,
        bar_size: Some(bar_size),
        extended_hours: false,
        grid: Grid::ONE,
        layout_open: false,
        same_size: false,
        list_open: false,
        settings_open: false,
        can_switch: true,
        indicators_open: false,
        chart_style: kw_core::ChartStyle::Candles,
        chart_style_open: false,
        continuous: None,
    };
    let extra = |p: &Pane, several: bool| Extras {
        status: p.overlay_text(),
        name: Some(if several {
            p.display_name()
        } else {
            format!("{} · {}", p.display_name(), p.bar_size_effective().label())
        }),
        drawings: None,
        auto_hover: false,
        ..Extras::default()
    };

    // Einzeln mit Kopfleiste: Verhältnis mit Fadenkreuz, wartende Formel.
    for (tag, mut p, symbol) in [
        ("1x1-verhaeltnis", ratio(), "SPY/QQQ"),
        ("1x1-wartet", waiting(), "(AAPL+MSFT)/2"),
    ] {
        let (lw, lh, scale) = (1400.0, 840.0, 2.0);
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let state = top_state(symbol, p.bar_size_effective());
        let topbar = TopBarLayout::new(w, h, scale, metrics, &state).unwrap();
        let area = PlotRect {
            x0: 0,
            y0: topbar.height as i32,
            width: w,
            height: h - topbar.height as u32,
        };
        let cells = raster::cells(area, Grid::ONE, raster::separator_px(scale));
        let layout = p.layout(cells[0], scale);
        p.input(
            Input::CursorMoved {
                x: f64::from(layout.plot.width) * 0.62,
                y: f64::from(layout.plot.height) * 0.45,
            },
            cells[0],
            scale,
        );
        let extras = [extra(&p, false)];
        let mut panes = vec![p];
        let (mut scene, _) = pane::compose(&mut panes, &cells, area, 0, scale, &extras);
        topbar_scene(&topbar, &state, None, &mut scene);
        render_ppm(
            &g,
            (w, h, scale),
            Palette::of_theme(Theme::Standard),
            &scene,
            &out.join(format!("{tag}.ppm")),
        );
    }

    // Raster 2 × 1: Verhältnis und Spread, hell und schwarz.
    for (tag, theme) in [
        ("2x1-standard", Theme::Standard),
        ("2x1-schwarz", Theme::Black),
    ] {
        let scale = 2.0;
        let (w, h) = (2800, 1400);
        let area = PlotRect {
            x0: 0,
            y0: 0,
            width: w,
            height: h,
        };
        let grid = Grid::new(2, 1).unwrap();
        let cells = raster::cells(area, grid, raster::separator_px(scale));
        let mut panes = vec![ratio(), spread()];
        for p in &mut panes {
            p.raster = true;
        }
        let extras: Vec<Extras> = panes.iter().map(|p| extra(p, true)).collect();
        let (scene, _) = pane::compose(&mut panes, &cells, area, 1, scale, &extras);
        render_ppm(
            &g,
            (w, h, scale),
            Palette::of_theme(theme),
            &scene,
            &out.join(format!("{tag}.ppm")),
        );
    }

    // Watchlist mit Formelzeilen; die aktive ist die gezeigte Formel.
    let mut list = Watchlist::parse("SPY\n=SPY/QQQ\n=ES-NQ\n=(AAPL+MSFT)/2\n=GLD*10+5\n");
    let quote = |key: &str, last: f64, close: f64, tick: f64| QuoteRow {
        key: key.into(),
        quote: Quote {
            last: Some(last),
            close: Some(close),
        },
        min_tick: Some(tick),
        status: QuoteStatus::Live,
        stale: false,
        delayed: false,
        name: None,
        unknown: false,
        premarket: false,
        last_ticks: Vec::new(),
        con_id: None,
        generation: 0,
    };
    list.set_quotes(vec![
        quote("SPY", 603.12, 598.40, 0.01),
        quote("QQQ", 521.77, 523.10, 0.01),
        quote("ES", 6041.25, 6012.50, 0.25),
        quote("NQ", 21104.50, 21170.00, 0.25),
        quote("AAPL", 231.40, 229.95, 0.01),
        quote("GLD", 241.18, 242.02, 0.01),
    ]);
    let current = Item::parse("=SPY/QQQ");
    let entries = list.entries(current.as_ref());
    for e in &entries {
        if let kw_core::SidebarEntry::Row(r) = e {
            println!("Zeile {:<16} {:>12} {:>8}", r.symbol, r.price, r.change);
        }
    }
    let scale = 2.0;
    let (w, h) = (2400, 1200);
    let sidebar = SidebarLayout::new(w, h, scale, metrics).expect("Leiste passt");
    let area = PlotRect {
        x0: 0,
        y0: 0,
        width: sidebar.chart_width(),
        height: h,
    };
    let cells = raster::cells(area, Grid::ONE, raster::separator_px(scale));
    let mut panes = vec![ratio()];
    let extras = [extra(&panes[0], false)];
    let (mut scene, _) = pane::compose(&mut panes, &cells, area, 0, scale, &extras);
    sidebar_scene(
        &sidebar,
        crate::watchlist::TITLE,
        &entries,
        0,
        Some(crate::watchlist::HINT),
        &mut scene,
    );
    render_ppm(
        &g,
        (w, h, scale),
        Palette::of_theme(Theme::Standard),
        &scene,
        &out.join("watchlist.ppm"),
    );

    // Grenzfälle (Bildprüfung „Formeln“): ganze Fenster wie in der App
    // ([`formula_shot`]) mit langer Formel, Spread um null, kleinen Werten,
    // Raster 3 × 2 und schwarzem Farbschema.
    let index = |con_id: i64, symbol: &str| {
        LiveEvent::Instrument(Box::new(Instrument {
            con_id,
            kind: InstrumentKind::Index,
            symbol: symbol.into(),
            local_symbol: symbol.into(),
            exchange: "CBOE".into(),
            primary_exchange: None,
            trading_class: symbol.into(),
            currency: "USD".into(),
            multiplier: None,
            min_tick: 0.01,
            time_zone: "US/Central".into(),
            contract_month: None,
            last_trade_date: None,
            liquid_hours: None,
            trading_hours: None,
        }))
    };
    // Längste Eingabe: 48 Zeichen, sechs Ticker.
    let long_text = "(AAPL+MSFT+GOOGL+AMZN+META+NVDA)/6*0.1234+1000.5";
    assert_eq!(long_text.chars().count(), crate::entry::MAX_FORMULA_LEN);
    let long = || {
        let mut p = formula_pane(long_text, BarSize::M5, 40);
        let parts = [
            ("AAPL", 230.0, 3.0, 11.0),
            ("MSFT", 430.0, 5.0, 13.0),
            ("GOOGL", 175.0, 2.5, 17.0),
            ("AMZN", 210.0, 3.5, 19.0),
            ("META", 610.0, 8.0, 23.0),
            ("NVDA", 140.0, 4.0, 29.0),
        ];
        for (k, (symbol, base, amp, period)) in parts.into_iter().enumerate() {
            let id = 40 + k as u64;
            p.event_from(id, instrument(100 + k as i64, symbol, false));
            p.event_from(id, snapshot(series(200, 300, base, amp, period, 0.01)));
            p.event_from(id, live());
        }
        p
    };
    // NQ-ES*3.5 in 15 Minuten: pendelt um null, Tausender mit Minus.
    let crossing = || {
        let mut p = formula_pane("NQ-ES*3.5", BarSize::M15, 50);
        p.event_from(50, instrument(6, "NQ", true));
        p.event_from(50, snapshot(series(200, 900, 21000.0, 800.0, 19.0, 0.25)));
        p.event_from(50, live());
        p.event_from(51, instrument(7, "ES", true));
        p.event_from(51, snapshot(series(200, 900, 6000.0, 40.0, 11.0, 0.25)));
        p.event_from(51, live());
        p
    };
    // 1/VIX um 0,05 mit feinem Tick.
    let inverse = || {
        let mut p = formula_pane("1/VIX", BarSize::M5, 60);
        p.event_from(60, index(8, "VIX"));
        p.event_from(60, snapshot(series(200, 300, 19.0, 2.5, 21.0, 0.01)));
        p.event_from(60, live());
        p
    };
    let scaled = || {
        let mut p = formula_pane("GLD*10+5", BarSize::H1, 70);
        p.event_from(70, instrument(9, "GLD", false));
        p.event_from(70, snapshot(series(160, 3600, 241.0, 2.0, 15.0, 0.01)));
        p.event_from(70, live());
        p
    };
    for p in [long(), crossing(), inverse(), scaled(), spread()] {
        let (lo, hi) = p
            .chart
            .bars
            .iter()
            .fold((f64::MAX, f64::MIN), |(lo, hi), b| {
                (lo.min(b.low), hi.max(b.high))
            });
        println!(
            "{}: {} Kerzen, {lo} bis {hi}, letzter Schluss {}, Tick {}, Achse {} Zeichen, \
             Mindestgröße Fenster {:?}, Zelle {:?}",
            p.display_name(),
            p.chart.bars.len(),
            p.chart.bars.last().unwrap().close,
            p.chart.min_tick,
            p.axes.price_chars,
            p.axes.min_window,
            p.axes.min_cell,
        );
    }

    // Watchlist mit langer Formel (aktiv) und den Formeln der Grenzfälle.
    let mut list = Watchlist::parse(&format!(
        "SPY\n={long_text}\n=NQ-ES*3.5\n=1/VIX\n=ES-NQ\n=GLD*10+5\n"
    ));
    list.set_quotes(vec![
        quote("SPY", 603.12, 598.40, 0.01),
        quote("ES", 6041.25, 6012.50, 0.25),
        quote("NQ", 21104.50, 21170.00, 0.25),
        quote("AAPL", 231.40, 229.95, 0.01),
        quote("MSFT", 431.05, 433.20, 0.01),
        quote("GOOGL", 176.12, 175.30, 0.01),
        quote("AMZN", 211.48, 209.90, 0.01),
        quote("META", 612.75, 608.10, 0.01),
        quote("NVDA", 141.33, 139.02, 0.01),
        quote("VIX", 18.42, 19.10, 0.01),
        quote("GLD", 241.18, 242.02, 0.01),
    ]);
    let entries_long = list.entries(Item::parse(&format!("={long_text}")).as_ref());
    for e in &entries_long {
        if let kw_core::SidebarEntry::Row(r) = e {
            println!(
                "Zeile {:<50} {:>12} {:>8} aktiv {}",
                r.symbol, r.price, r.change, r.current
            );
        }
    }
    let entries_spread = list.entries(Item::parse("=NQ-ES*3.5").as_ref());

    let one = |logical, scale, cursor, search, list, theme| FormulaShot {
        logical,
        scale,
        grid: Grid::ONE,
        active: 0,
        theme,
        search,
        list,
        cursor,
        drag_axis: 0.0,
    };
    let light = Theme::Standard;
    let none: Option<&[kw_core::SidebarEntry]> = None;
    // Kopfleiste mit langer Formel: breit, mittel, schmal und beim Tippen.
    let typed = "(AAPL+MSFT+GOOGL+AMZN+META+NVDA)/6*0,1234+1000,5";
    for (tag, logical, scale, search) in [
        ("lang-breit", (1400.0, 840.0), 2.0, None),
        ("lang-mittel", (900.0, 560.0), 2.0, None),
        ("lang-schmal", (0.0, 0.0), 1.5, None),
        ("lang-schmal-1x", (0.0, 0.0), 1.0, None),
        ("lang-tippen-leer", (900.0, 560.0), 2.0, Some("")),
        ("lang-tippen", (900.0, 560.0), 2.0, Some(typed)),
        ("lang-tippen-schmal", (0.0, 0.0), 1.5, Some(typed)),
    ] {
        let mut panes = vec![long()];
        let shot = one(logical, scale, Some((0.55, 0.5)), search, none, light);
        formula_shot(&g, &mut panes, &shot, &out.join(format!("1x1-{tag}.ppm")));
    }
    // Spread um null und ES-NQ bei schmaler Preisachse, mit und ohne
    // Fadenkreuz, dazu manuell gestaucht (breitere Achse).
    for (tag, make, logical, scale, cursor, drag) in [
        ("spread-null-breit", 0, (1200.0, 700.0), 2.0, None, 0.0),
        (
            "spread-null-kreuz",
            0,
            (1200.0, 700.0),
            2.0,
            Some((0.4, 0.8)),
            0.0,
        ),
        (
            "spread-null-schmal",
            0,
            (0.0, 0.0),
            1.5,
            Some((0.7, 0.3)),
            0.0,
        ),
        ("spread-null-schmal-1x", 0, (0.0, 0.0), 1.0, None, 0.0),
        ("spread-null-gestaucht", 0, (900.0, 560.0), 2.0, None, 0.35),
        (
            "spread-minus-kreuz",
            1,
            (1200.0, 700.0),
            2.0,
            Some((0.5, 0.6)),
            0.0,
        ),
        (
            "spread-minus-schmal",
            1,
            (0.0, 0.0),
            1.5,
            Some((0.3, 0.2)),
            0.0,
        ),
        (
            "spread-minus-schmal-1x",
            1,
            (0.0, 0.0),
            1.0,
            Some((0.6, 0.7)),
            0.0,
        ),
    ] {
        let mut panes = vec![if make == 0 { crossing() } else { spread() }];
        let shot = FormulaShot {
            drag_axis: drag,
            ..one(logical, scale, cursor, None, none, light)
        };
        formula_shot(&g, &mut panes, &shot, &out.join(format!("1x1-{tag}.ppm")));
    }
    // Kleine Werte: 1/VIX.
    for (tag, logical, scale, cursor) in [
        ("kehrwert-breit", (1200.0, 700.0), 2.0, Some((0.6, 0.4))),
        ("kehrwert-schmal", (0.0, 0.0), 1.5, Some((0.5, 0.5))),
        ("kehrwert-schmal-1x", (0.0, 0.0), 1.0, None),
    ] {
        let mut panes = vec![inverse()];
        let shot = one(logical, scale, cursor, None, none, light);
        formula_shot(&g, &mut panes, &shot, &out.join(format!("1x1-{tag}.ppm")));
    }
    // Raster 3 × 2: lange Formel, Spreads, wartende, Kehrwert, Faktor.
    let grid32 = Grid::new(3, 2).unwrap();
    for (tag, logical, scale, active, cursor, theme, with_list) in [
        ("3x2-gross", (1600.0, 900.0), 2.0, 1, None, light, true),
        (
            "3x2-kreuz",
            (1600.0, 900.0),
            2.0,
            1,
            Some((0.5, 0.7)),
            light,
            true,
        ),
        (
            "3x2-kreuz-lang",
            (1600.0, 900.0),
            2.0,
            2,
            Some((0.5, 0.5)),
            light,
            true,
        ),
        ("3x2-klein", (0.0, 0.0), 1.5, 0, None, light, false),
        (
            "3x2-klein-1x",
            (0.0, 0.0),
            1.0,
            4,
            Some((0.4, 0.4)),
            light,
            false,
        ),
        (
            "3x2-schwarz",
            (1600.0, 900.0),
            2.0,
            2,
            None,
            Theme::Black,
            true,
        ),
    ] {
        let mut panes = vec![ratio(), crossing(), long(), waiting(), inverse(), spread()];
        for p in &mut panes {
            p.raster = true;
        }
        let shot = FormulaShot {
            grid: grid32,
            active,
            ..one(
                logical,
                scale,
                cursor,
                None,
                with_list.then_some(if active == 2 {
                    &entries_long[..]
                } else {
                    &entries_spread[..]
                }),
                theme,
            )
        };
        formula_shot(&g, &mut panes, &shot, &out.join(format!("{tag}.ppm")));
    }
    // Schwarzes Farbschema mit Watchlist: aktive lange Formel mit `…`.
    for (tag, logical, scale, cursor) in [
        ("watchlist-schwarz", (1400.0, 760.0), 2.0, None),
        (
            "watchlist-schwarz-kreuz",
            (1400.0, 760.0),
            2.0,
            Some((0.5, 0.4)),
        ),
        ("watchlist-schwarz-1x", (1100.0, 640.0), 1.0, None),
    ] {
        let mut panes = vec![long()];
        let shot = one(
            logical,
            scale,
            cursor,
            None,
            Some(&entries_long[..]),
            Theme::Black,
        );
        formula_shot(&g, &mut panes, &shot, &out.join(format!("{tag}.ppm")));
    }
    // Ein Raster mit nur dem Kehrwert und `GLD*10+5` (Name und Legende).
    let mut panes = vec![inverse(), scaled()];
    for p in &mut panes {
        p.raster = true;
    }
    let shot = FormulaShot {
        grid: Grid::new(1, 2).unwrap(),
        ..one((0.0, 0.0), 2.0, Some((0.5, 0.5)), None, none, light)
    };
    formula_shot(&g, &mut panes, &shot, &out.join("1x2-klein.ppm"));
    println!("Formel-Bilder unter {}", out.display());
}

/// Ein Fenster der Bildprüfung „Formeln“ ([`formula_shot`]).
struct FormulaShot<'a> {
    /// Gewünschte Größe in logischen Pixeln; kleinere wachsen wie in
    /// `ChartWindow::apply_min_size` auf die Mindestgröße.
    logical: (f64, f64),
    scale: f64,
    grid: kw_core::Grid,
    /// Aktive Zelle (Kopfleiste, Watchlist, Maus).
    active: usize,
    theme: kw_core::Theme,
    /// Getippter Text im Symbolfeld.
    search: Option<&'a str>,
    /// Einträge der Watchlist rechts.
    list: Option<&'a [kw_core::SidebarEntry]>,
    /// Maus in der aktiven Zelle als Anteil der Kerzenfläche.
    cursor: Option<(f64, f64)>,
    /// Ziehen an der Preisachse nach unten um diesen Anteil der Höhe
    /// (manuelle Preisskala); 0 ohne.
    drag_axis: f64,
}

/// Zeichnet `panes` als Fenster wie `ChartWindow::redraw`: Kopfleiste über
/// die volle Breite, Werkzeugleiste links, Watchlist rechts (wenn den
/// Charts ihre Mindestbreite bleibt), Zellen aus `raster::cells` und
/// Extras wie in der App (Name mit Kerzengröße, Zustand, Preislinie,
/// Gitter, Log, »). Meldet Größe, Lage des Symbolfelds und je Zelle die
/// Achse.
fn formula_shot(
    g: &Headless,
    panes: &mut [crate::pane::Pane],
    shot: &FormulaShot<'_>,
    path: &Path,
) {
    use kw_core::chart::MIN_WINDOW_LOGICAL;
    use kw_core::raster;
    use kw_core::{
        PlotRect, RailState, SidebarLayout, ToolRailLayout, TopBarHit, TopBarLayout, TopBarState,
        add_mark_scene, sidebar_scene_hover, sidebar_width_logical, toolrail_scene,
        toolrail_width_logical, topbar_height_logical, topbar_scene,
    };

    use crate::pane::{self, Extras};

    let metrics = panes[0].axes.metrics;
    let scale = shot.scale;
    // Mindestgröße wie `ChartWindow::chart_min_size` und `min_size`.
    let (cw, ch) = if shot.grid == kw_core::Grid::ONE {
        panes[0].axes.min_window
    } else {
        let (w, h) = panes.iter().fold((0.0_f64, 0.0_f64), |(w, h), p| {
            (w.max(p.axes.min_cell.0), h.max(p.axes.min_cell.1))
        });
        let (cols, rows) = (f64::from(shot.grid.cols), f64::from(shot.grid.rows));
        (
            (cols * w + (cols - 1.0) * 2.0).max(MIN_WINDOW_LOGICAL.0),
            (rows * h + (rows - 1.0) * 2.0).max(MIN_WINDOW_LOGICAL.1),
        )
    };
    let list_w = shot.list.map_or(0.0, |_| sidebar_width_logical(metrics));
    let min_w = cw + toolrail_width_logical() + list_w;
    let min_h = ch + topbar_height_logical(metrics);
    let (lw, lh) = (shot.logical.0.max(min_w), shot.logical.1.max(min_h));
    let (w, h) = ((lw * scale).round() as u32, (lh * scale).round() as u32);

    let active = &panes[shot.active];
    let name = active.display_name();
    let state = TopBarState {
        symbol: &name,
        search_text: shot.search,
        search_invalid: false,
        bar_size: Some(active.bar_size_effective()),
        extended_hours: false,
        grid: shot.grid,
        layout_open: false,
        same_size: false,
        list_open: shot.list.is_some(),
        settings_open: false,
        can_switch: true,
        indicators_open: false,
        chart_style: kw_core::ChartStyle::Candles,
        chart_style_open: false,
        continuous: None,
    };
    let topbar = TopBarLayout::new(w, h, scale, metrics, &state).expect("Kopfleiste");
    let top_h = topbar.height;
    let rail = ToolRailLayout::new(w, h, top_h, scale)
        .filter(|r| (i64::from(w) - r.width) as f64 / scale + 0.5 >= cw);
    let rail_w = rail.as_ref().map_or(0, |r| r.width);
    let sidebar = shot.list.and_then(|_| {
        SidebarLayout::with_top(w, h, top_h, scale, metrics)
            .filter(|l| (i64::from(l.chart_width()) - rail_w) as f64 / scale + 0.5 >= cw)
    });
    let right = sidebar
        .as_ref()
        .map_or(i64::from(w), |l| i64::from(l.chart_width()));
    let area = PlotRect {
        x0: rail_w as i32,
        y0: top_h as i32,
        width: (right - rail_w).max(0) as u32,
        height: (i64::from(h) - top_h).max(0) as u32,
    };
    let cells = raster::cells(area, shot.grid, raster::separator_px(scale));

    // Maus und Ziehen an der Preisachse in der aktiven Zelle.
    let cell = cells[shot.active];
    let p = &mut panes[shot.active];
    let plot = p.layout(cell, scale).plot;
    let (pw, ph) = (f64::from(plot.width), f64::from(plot.height));
    if shot.drag_axis > 0.0 {
        let x = pw + 12.0 * scale;
        p.input(Input::CursorMoved { x, y: ph * 0.5 }, cell, scale);
        p.input(Input::Press, cell, scale);
        p.input(
            Input::CursorMoved {
                x,
                y: ph * (0.5 + shot.drag_axis),
            },
            cell,
            scale,
        );
        p.input(Input::Release, cell, scale);
        p.input(Input::CursorLeft, cell, scale);
    }
    if let Some((fx, fy)) = shot.cursor {
        let plot = p.layout(cell, scale).plot;
        let (pw, ph) = (f64::from(plot.width), f64::from(plot.height));
        p.input(
            Input::CursorMoved {
                x: pw * fx,
                y: ph * fy,
            },
            cell,
            scale,
        );
    }

    let several = cells.len() > 1;
    let extras: Vec<Extras> = panes
        .iter()
        .map(|p| Extras {
            status: p.overlay_text(),
            name: Some(format!(
                "{} · {}",
                p.display_name(),
                p.bar_size_effective().label()
            )),
            // Wie `ChartWindow::redraw`: kein Log-Knopf bei Werten bis null.
            show_log: p.shows_log(true),
            show_grid: true,
            show_last_price: true,
            show_jump: true,
            ..Extras::default()
        })
        .collect();
    let (mut scene, _) = pane::compose(panes, &cells, area, shot.active, scale, &extras);
    topbar_scene(&topbar, &state, None, &mut scene);
    if let Some(r) = rail.as_ref() {
        toolrail_scene(r, RailState::default(), None, &mut scene);
    }
    if let (Some(l), Some(entries)) = (sidebar.as_ref(), shot.list) {
        sidebar_scene_hover(
            l,
            crate::watchlist::TITLE,
            entries,
            0,
            Some(crate::watchlist::HINT),
            None,
            &mut scene,
        );
        add_mark_scene(l, false, &mut scene);
    }
    render_ppm(
        g,
        (w, h, scale),
        Palette::of_theme(shot.theme),
        &scene,
        path,
    );

    // Bericht: Größe, Symbolfeld und die Kerzengrößen daneben, je Zelle
    // Kerzenfläche, Achse und ob das Fadenkreuz passt.
    let (sx, _, sw, _) = topbar.symbol_box;
    let y = topbar.height as f64 / 2.0;
    let sizes: Vec<String> = (0..w)
        .step_by(2)
        .filter_map(|x| match topbar.hit(f64::from(x), y) {
            Some(TopBarHit::BarSize(s)) => Some((x, s)),
            _ => None,
        })
        .fold(Vec::<(u32, kw_core::BarSize)>::new(), |mut acc, (x, s)| {
            if acc.last().is_none_or(|&(_, l)| l != s) {
                acc.push((x, s));
            }
            acc
        })
        .into_iter()
        .map(|(x, s)| format!("{}@{x}", s.label()))
        .collect();
    println!(
        "{}: {lw:.0}×{lh:.0} logisch bei {scale} ({w}×{h}), Mindestgröße {min_w:.0}×{min_h:.0}, \
         Werkzeugleiste {}, Watchlist {}, Symbolfeld x {sx}..{} für {:?}, Kerzengrößen {}",
        path.file_name().unwrap().to_string_lossy(),
        if rail.is_some() { "ja" } else { "nein" },
        if sidebar.is_some() { "ja" } else { "nein" },
        sx + sw,
        shot.search.unwrap_or(&name),
        sizes.join(" "),
    );
    for (k, (p, cell)) in panes.iter().zip(&cells).enumerate() {
        let layout = p.layout(*cell, scale);
        println!(
            "  Zelle {k} {}: {}×{} ({:.0}×{:.0} logisch), Fläche {}, Achse {} px, passt {}, \
             Mindestgröße {:?}{}",
            p.display_name(),
            cell.width,
            cell.height,
            f64::from(cell.width) / scale,
            f64::from(cell.height) / scale,
            layout.plot.width,
            layout.width - layout.plot.width,
            p.fits(*cell, scale),
            if several {
                p.axes.min_cell
            } else {
                p.axes.min_window
            },
            if p.nav.manual_price() {
                ", manuelle Preisskala"
            } else {
                ""
            },
        );
    }
}

/// Werkzeugleiste, Kontextmenü, Kontextleiste, Tooltips und Alarm-Hinweise
/// in allen Zuständen, bei Skalierung 1, 1,5 und 2 in beiden Farben:
/// `cargo test -p kerzen-watch -- --ignored snapshot_werkzeuge`
/// legt die Bilder unter `captures/werkzeuge/` ab (nur künstliche Daten).
#[test]
#[ignore = "von Hand: legt Bilder unter captures/werkzeuge/ ab"]
fn snapshot_werkzeuge() {
    use kw_core::context_menu::{
        EXTENDED_HOURS_LABEL, GRID_LABEL, KEY_LEVELS_LABEL, LOG_SCALE_LABEL, SESSION_BREAKS_LABEL,
    };
    use kw_core::settings::POSITIONS_LABEL;
    use kw_core::{
        AlertToastLayout, ContextAction, ContextEntry, ContextMenuLayout, DrawAnchor, DrawTool,
        Drawing, DrawingBarHit, DrawingBarLayout, DrawingColor, DrawingShape, LineStyle,
        MeasureOverlay, PlotRect, RailHit, RailState, StrokeWidth, Theme, ToolRailLayout,
        TooltipSide, alert_toast_scene, context_menu_scene, drawing_bar_scene, toolrail_scene,
        tooltip_scene,
    };

    use crate::pane::{self, Extras, Pane, PaneDrawings};

    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../captures/werkzeuge");
    std::fs::create_dir_all(&out).unwrap();
    let g = Headless::new().expect("Grafikadapter");
    let metrics = kw_render::metrics();
    let base = Chart::synthetic();
    let bar = |back: usize| base.bars[base.bars.len() - back];
    let at = |back: usize, price: f64| DrawAnchor {
        time: bar(back).time,
        price,
    };
    let drawing = |id, shape, color, style, width| Drawing {
        id,
        shape,
        color,
        style,
        width,
    };
    let drawings = vec![
        drawing(
            1,
            DrawingShape::Trendline {
                a: at(120, bar(120).low),
                b: at(70, bar(70).high),
            },
            DrawingColor::Blue,
            LineStyle::Solid,
            StrokeWidth::Medium,
        ),
        drawing(
            2,
            DrawingShape::HorizontalLine {
                price: bar(30).close,
            },
            DrawingColor::Violet,
            LineStyle::Dashed,
            StrokeWidth::Thin,
        ),
    ];

    for (tag, theme, lw, lh, scale) in [
        ("standard-1x", Theme::Standard, 1200.0, 720.0, 1.0),
        ("schwarz-1.5x", Theme::Black, 1200.0, 720.0, 1.5),
        ("schwarz-2x", Theme::Black, 1200.0, 800.0, 2.0),
        ("niedrig-schwarz-2x", Theme::Black, 900.0, 300.0, 2.0),
        ("leer-schwarz-2x", Theme::Black, 1200.0, 720.0, 2.0),
    ] {
        let (w, h) = ((lw * scale) as u32, (lh * scale) as u32);
        let (low, empty) = (tag.starts_with("niedrig"), tag.starts_with("leer"));
        let first = if low { 4 } else { 0 };
        let rail = ToolRailLayout::with_scroll(w, h, 0, scale, first).unwrap();
        let area = PlotRect {
            x0: rail.width as i32,
            y0: 0,
            width: w - rail.width as u32,
            height: h,
        };
        let extras = Extras {
            show_grid: true,
            show_last_price: true,
            drawings: (!empty).then(|| PaneDrawings {
                bar_seconds: base.bar_size.seconds(),
                weekend: None,
                drawings: drawings.clone(),
                draft: None,
                selected: Some(1),
                hovered: None,
                measure: Some(MeasureOverlay {
                    a: at(60, bar(60).close),
                    b: at(36, bar(60).close + 14.0),
                }),
                magnet_snap: Some(at(20, bar(20).high)),
                hidden: false,
            }),
            ..Extras::default()
        };
        let mut panes = [Pane::new(1, base.clone(), None, metrics)];
        let (mut scene, _) = pane::compose(&mut panes, &[area], area, 0, scale, &[extras]);
        let state = if empty {
            RailState::default()
        } else {
            RailState {
                active: DrawTool::Trendline,
                magnet: true,
                stay_in_tool: true,
                hidden: theme == Theme::Standard,
                has_selection: true,
                has_drawings: true,
            }
        };
        let hover = if low {
            RailHit::Tool(DrawTool::FibRetracement)
        } else {
            RailHit::Delete
        };
        toolrail_scene(&rail, state, Some(hover), &mut scene);
        let y = (0..h).find(|&y| rail.hit(f64::from(w.min(20)), f64::from(y)) == Some(hover));
        let tip = y.and_then(|y| rail.tooltip_at(20.0, f64::from(y), state));

        let bar_l = DrawingBarLayout::new(area, scale, metrics).unwrap();
        let mut shown = drawings[0].clone();
        let mut bar_hover = DrawingBarHit::Color(DrawingColor::Red);
        if theme == Theme::Standard {
            (shown.style, shown.width) = (LineStyle::Dashed, StrokeWidth::Thin);
            bar_hover = DrawingBarHit::Delete;
        }
        if !empty {
            drawing_bar_scene(&bar_l, &shown, Some(bar_hover), &mut scene);
        }

        let mut entries = vec![
            ContextEntry::command("Linien-Alarm anlegen", ContextAction::AddDrawingAlert(1)),
            ContextEntry::command("Zeichnung löschen", ContextAction::RemoveDrawing(1)),
            ContextEntry::command(
                "Alarm bei 2,785.25 anlegen (Alt+A)",
                ContextAction::AddPriceAlert(2785.25),
            ),
            ContextEntry::command(
                "Horizontale Linie bei 2,785.25",
                ContextAction::AddHorizontalLine(2785.25),
            ),
            ContextEntry::Separator,
            ContextEntry::command("Preisskala automatisch", ContextAction::ResetPriceScale),
        ];
        for (label, on, action) in [
            (LOG_SCALE_LABEL, false, ContextAction::ToggleLogScale),
            (
                EXTENDED_HOURS_LABEL,
                true,
                ContextAction::ToggleExtendedHours,
            ),
            (GRID_LABEL, true, ContextAction::ToggleGrid),
            (
                SESSION_BREAKS_LABEL,
                false,
                ContextAction::ToggleSessionBreaks,
            ),
            (KEY_LEVELS_LABEL, true, ContextAction::ToggleKeyLevels),
            (POSITIONS_LABEL, true, ContextAction::TogglePositions),
        ] {
            entries.push(ContextEntry::toggle(label, on, action));
        }
        entries.push(ContextEntry::command(
            "Alle Alarme löschen (3)",
            ContextAction::AskClearSymbolAlerts,
        ));
        let anchor = (f64::from(w) * 0.3, f64::from(h) * 0.3);
        let menu = ContextMenuLayout::new(anchor, w, h, scale, metrics, &entries).unwrap();
        context_menu_scene(&menu, Some(if low { 0 } else { 1 }), &mut scene);

        // Vier Hinweise untereinander: Alarm, weitere, Notiz, Erklärung.
        let right = pane::toast_right_edge(&panes, &[area], scale).unwrap_or(i64::from(w));
        let mut top = 0;
        for (text, more) in [
            ("IB · Alarm SPY ▲ 506.30 (Ziel 506.25)", 0),
            ("IB · Alarm QQQ ▼ 498.10 (Ziel 498.25)", 3),
            (
                "Wochenende ~ · Alarm ES ▲ 6,052.25 – Ausbruch über das Hoch der letzten \
                 beiden Wochen, Stopp nachziehen",
                1,
            ),
            ("SPY, QQQ · kein IB-Echtzeitkurs für Alarm", 0),
        ] {
            let toast = AlertToastLayout::new(top, right, w, h, scale, metrics, text, more);
            if let Some(toast) = toast {
                alert_toast_scene(&toast, &mut scene);
                top = toast.y0 + toast.height;
            }
        }
        if let Some((anchor, tip)) = tip {
            tooltip_scene(
                anchor,
                &tip,
                TooltipSide::Right,
                w,
                h,
                scale,
                metrics,
                &mut scene,
            );
        }
        render_ppm(
            &g,
            (w, h, scale),
            Palette::of_theme(theme),
            &scene,
            &out.join(format!("{tag}.ppm")),
        );
    }
}
