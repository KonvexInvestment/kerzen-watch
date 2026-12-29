use super::*;
use crate::indicators::{Category, Indicator::*, MAX_INDICATORS};

const METRICS: TextMetrics = TextMetrics {
    advance: 7.8,
    line_height: 16.0,
};

#[test]
fn filters_partition_the_catalog_and_cycle_both_ways() {
    let mut lib = Library::default();
    let mut all = Vec::new();
    for category in Category::ALL {
        let filter = Filter::Category(category);
        lib.act(Hit::Filter(filter), &mut vec![], 5);
        let entries = lib.results(&[]);
        assert!(!entries.is_empty());
        assert_eq!(entries.len(), lib.count(filter, &[]));
        assert!(entries.iter().all(|i| i.info().category == category));
        all.extend(entries);
    }
    assert_eq!(all.len(), Indicator::MENU.len());
    assert!(Indicator::MENU.iter().all(|i| all.contains(i)));
    let mut filter = Filter::All;
    for expected in Filter::all() {
        assert_eq!(filter, expected);
        assert_eq!(filter.next(false).next(true), expected);
        filter = filter.next(false);
    }
    assert_eq!(filter, Filter::All);
}

#[test]
fn search_finds_names_aliases_descriptions_and_custom_commands() {
    let mut lib = Library::default();
    let mut chosen = vec![Sma(50), Sma(200), Ema(9)];
    let cap = 4;
    for (query, expected) in [
        ("RSI", Rsi(14)),
        ("EMA", Ema(9)),
        (" /sma ", Sma(50)),
        ("sma200", Sma(200)),
        ("/sma 21", Sma(21)),
        ("Supertrend 7 2,5", Supertrend(7, 25)),
        ("volatilitaet keltner", Keltner(20, 10, 20)),
        ("relative staerke", Rsi(14)),
        ("exponential moving average", Ema(9)),
        ("volume profile", VolumeProfile(24)),
        ("ichimoku kinko hyo", Ichimoku(9, 26, 52, 26)),
        ("+DI", Adx(14)),
        ("−di", Adx(14)),
        ("trend hull", Hma(20)),
        ("kaNaL donchian", Donchian(20)),
        ("w%r", WilliamsR(14)),
        ("Trendlinie", Supertrend(10, 30)),
    ] {
        lib.act(Hit::Clear, &mut chosen, cap);
        lib.input(query, &chosen);
        assert_eq!(lib.mark, Some(expected), "{query}");
        assert_eq!(lib.results(&chosen)[0], expected, "{query}");
    }
    lib.act(Hit::Clear, &mut chosen, cap);
    lib.input("/macd 30 20", &chosen);
    assert!(lib.results(&chosen).is_empty());
    assert_eq!(lib.mark, None);
    lib.act(Hit::Clear, &mut chosen, cap);
    lib.input("sma 50", &chosen);
    lib.act(Hit::Filter(Filter::Active), &mut chosen, cap);
    assert!(lib.query.is_empty());
    assert_eq!(lib.results(&chosen), chosen);
    lib.input("sma", &chosen);
    assert_eq!(lib.results(&chosen), [Sma(50), Sma(200)]);
    lib.input(" 21", &chosen);
    assert!(lib.results(&chosen).is_empty());
    lib.backspace(&chosen);
    lib.input("00", &chosen);
    assert_eq!(lib.results(&chosen), [Sma(200)]);
    lib.act(
        Hit::Filter(Filter::Category(Category::Volume)),
        &mut chosen,
        cap,
    );
    assert!(lib.results(&chosen).is_empty());
}

#[test]
fn favorites_are_per_kind_and_independent_of_the_chart_limit() {
    let mut lib = Library::default();
    let mut chosen = vec![Sma(50), Sma(200)];
    lib.act(Hit::Filter(Filter::Favorites), &mut chosen, 6);
    assert!(lib.results(&chosen).is_empty());
    let saved = Favorites::parse("sma,sma50,unbekannt,MA");
    lib.set_favorites(saved);
    assert_eq!(lib.results(&chosen), [Sma(50)]);
    assert!(saved.contains(Sma(200)));
    lib.move_mark(&chosen, 1, 6);
    lib.set_favorites(Favorites::default());
    assert!(lib.mark.is_none());
    for i in Indicator::MENU {
        let effect = lib.act(Hit::Favorite(i), &mut chosen, 6);
        assert_eq!(effect, Effect::Favorites(lib.favorites));
    }
    assert_eq!(lib.results(&chosen).len(), Indicator::MENU.len());
    assert_eq!(Favorites::parse(&lib.favorites.text()), lib.favorites);
    assert_eq!(chosen, [Sma(50), Sma(200)]);
}

#[test]
fn variants_can_be_added_changed_and_removed_individually() {
    let mut lib = Library::default();
    let mut chosen = vec![Sma(50), Ema(9)];
    lib.act(Hit::Configure(Sma(50)), &mut chosen, 6);
    lib.input("200", &chosen);
    assert_eq!(lib.act(Hit::AddAnother, &mut chosen, 6), Effect::Indicators);
    assert_eq!(chosen, [Sma(50), Ema(9), Sma(200)]);
    assert_eq!(lib.results(&chosen)[1], Sma(50));
    lib.act(Hit::Filter(Filter::Active), &mut chosen, 6);
    assert_eq!(lib.results(&chosen), chosen);
    lib.act(Hit::Configure(Sma(200)), &mut chosen, 6);
    lib.input("50", &chosen);
    assert_eq!(lib.act(Hit::Apply, &mut chosen, 6), Effect::None);
    assert!(lib.note.is_some());
    assert!(lib.editor.is_some());
    lib.act(Hit::Reset, &mut chosen, 6);
    assert_eq!(lib.editor.as_ref().unwrap().value(), Some(Sma(20)));
    lib.input("100", &chosen);
    assert_eq!(lib.act(Hit::Apply, &mut chosen, 6), Effect::Indicators);
    assert_eq!(chosen, [Sma(50), Ema(9), Sma(100)]);
    assert_eq!(lib.mark, Some(Sma(100)));
    lib.act(Hit::Toggle(Sma(50)), &mut chosen, 6);
    assert_eq!(chosen, [Ema(9), Sma(100)]);
    assert_eq!(lib.mark, None);
    lib.act(Hit::Configure(Ema(9)), &mut chosen, 6);
    lib.input("101", &chosen);
    lib.act(Hit::Back, &mut chosen, 6);
    assert!(lib.editor.is_none());
    assert_eq!(chosen, [Ema(9), Sma(100)]);
}

#[test]
fn one_switch_for_several_variants_turns_all_of_them_off() {
    let mut lib = Library::default();
    let mut chosen = vec![Sma(50), Volume, Sma(200)];
    assert_eq!(lib.variants(&chosen, Sma(50)), 2);
    assert_eq!(
        lib.act(Hit::Toggle(Sma(50)), &mut chosen, 6),
        Effect::Indicators
    );
    assert_eq!(chosen, [Volume]);
    // Getippte Zahlen meinen genau diese Variante.
    chosen = vec![Sma(50), Sma(200)];
    lib.input("sma 200", &chosen);
    assert_eq!(lib.variants(&chosen, Sma(200)), 1);
    lib.act(Hit::Toggle(Sma(200)), &mut chosen, 6);
    assert_eq!(chosen, [Sma(50)]);
}

#[test]
fn invalid_values_never_modify_the_chart_and_decimal_factors_step_by_tenths() {
    let mut lib = Library::default();
    let mut chosen = vec![];
    lib.act(Hit::Configure(Macd(12, 26, 9)), &mut chosen, 3);
    lib.input("26", &chosen);
    assert!(
        lib.editor
            .as_ref()
            .unwrap()
            .error()
            .unwrap()
            .contains("Schnell")
    );
    assert_eq!(lib.act(Hit::Apply, &mut chosen, 3), Effect::None);
    assert!(chosen.is_empty());
    lib.act(Hit::Back, &mut chosen, 3);
    lib.input("/st 7 3", &chosen);
    lib.act(Hit::Configure(lib.mark.unwrap()), &mut chosen, 3);
    lib.act(Hit::Field(1), &mut chosen, 3);
    lib.input("2,53", &chosen);
    assert_eq!(lib.act(Hit::Apply, &mut chosen, 3), Effect::None);
    assert!(chosen.is_empty());
    lib.backspace(&chosen);
    lib.act(Hit::Adjust(1, 1), &mut chosen, 3);
    lib.act(Hit::Adjust(0, -100), &mut chosen, 3);
    assert_eq!(lib.act(Hit::Apply, &mut chosen, 3), Effect::Indicators);
    assert_eq!(chosen, [Supertrend(1, 26)]);
    assert_eq!(lib.query, "/st 1 2.6");
    assert_eq!(lib.mark, Some(chosen[0]));
}

#[test]
fn sar_accepts_hundredths_and_rejects_an_invalid_step_without_saving() {
    let mut lib = Library::default();
    let mut chosen = vec![];
    lib.act(Hit::Configure(ParabolicSar(2, 20)), &mut chosen, 5);
    for bad in ["-0.1", "1e2", "0.001", "0,21"] {
        lib.act(Hit::Field(0), &mut chosen, 5);
        lib.input(bad, &chosen);
        assert!(lib.editor.as_ref().unwrap().error().is_some(), "{bad}");
        assert_eq!(lib.act(Hit::Apply, &mut chosen, 5), Effect::None);
    }
    lib.act(Hit::Reset, &mut chosen, 5);
    lib.act(Hit::Adjust(0, 1), &mut chosen, 5);
    lib.act(Hit::Field(1), &mut chosen, 5);
    lib.input("0,25", &chosen);
    assert_eq!(lib.act(Hit::Apply, &mut chosen, 5), Effect::Indicators);
    assert_eq!(chosen, [ParabolicSar(3, 25)]);
}

#[test]
fn at_capacity_one_can_still_replace_or_remove_an_entry() {
    let mut lib = Library::default();
    let mut chosen = Indicator::MENU[..MAX_INDICATORS].to_vec();
    let original = chosen.clone();
    assert_eq!(lib.act(Hit::Toggle(Hma(20)), &mut chosen, 5), Effect::None);
    assert!(lib.note.is_some());
    lib.act(Hit::Configure(Sma(20)), &mut chosen, 5);
    lib.input("50", &chosen);
    assert_eq!(lib.act(Hit::AddAnother, &mut chosen, 5), Effect::None);
    assert_eq!(chosen, original);
    assert!(lib.note.is_some());
    assert_eq!(lib.act(Hit::Apply, &mut chosen, 5), Effect::Indicators);
    assert_eq!(chosen[1], Sma(50));
    lib.act(Hit::Toggle(Volume), &mut chosen, 5);
    assert_eq!(
        lib.act(Hit::Toggle(Hma(20)), &mut chosen, 5),
        Effect::Indicators
    );
    assert_eq!(chosen.len(), MAX_INDICATORS);
}

#[test]
fn keyboard_marks_stay_visible_after_scrolling_and_resizing() {
    let mut lib = Library::default();
    let mut chosen = vec![];
    lib.move_mark(&chosen, i32::MAX, 10);
    assert_eq!(lib.mark, Indicator::MENU.last().copied());
    assert_eq!(lib.start(&Indicator::MENU, 2), Indicator::MENU.len() - 2);
    lib.scroll(&chosen, -5, 10);
    assert_eq!(lib.mark, None);
    lib.move_mark(&chosen, i32::MIN, 10);
    assert_eq!(lib.mark, Some(Volume));
    assert_eq!(lib.first, 0);
    lib.act(Hit::Page(1), &mut chosen, 10);
    assert_eq!(lib.mark, Some(Indicator::MENU[10]));
    lib.scroll(&chosen, i32::MAX, 4);
    assert_eq!(lib.first, Indicator::MENU.len() - 4);
    lib.input("xxxy", &chosen);
    assert_eq!(lib.first, 0);
    lib.move_mark(&chosen, -1, 1);
    assert!(lib.mark.is_none());
}

fn check_targets(layout: &IndicatorMenuLayout) {
    let (left, top, width, height) = layout.bounds;
    assert!(!layout.contains(left as f64 - 0.1, top as f64));
    assert!(layout.hit(0., 0.).is_none());
    for &(rect, hit) in &layout.targets {
        let (x, y, w, h) = layout.rect(rect);
        assert!(x >= left && y >= top && w > 0 && h > 0, "{hit:?}");
        assert!(x + w <= left + width && y + h <= top + height, "{hit:?}");
        let got = layout.hit((x + w / 2) as f64, (y + h / 2) as f64);
        assert_eq!(got, Some(hit), "{rect:?} {:?}", layout.bounds);
    }
}

#[test]
fn every_row_and_control_is_reachable_in_small_and_scaled_windows() {
    for scale in [1.0, 1.15, 1.25, 1.5, 2.0] {
        for (lw, lh) in [
            (340, 228),
            (360, 240),
            (485, 412),
            (741, 360),
            (766, 500),
            (1200, 800),
        ] {
            let w = (f64::from(lw) * scale).ceil() as u32;
            let h = (f64::from(lh) * scale).ceil() as u32;
            let study = StochRsi(14, 14, 3, 3);
            let mut chosen = vec![study];
            let mut lib = Library::default();
            let layout = |l: &Library, c: &[Indicator]| {
                IndicatorMenuLayout::new(w, h, scale, METRICS, c, l).unwrap()
            };
            let mut seen = Vec::new();
            loop {
                let menu = layout(&lib, &chosen);
                check_targets(&menu);
                for filter in Filter::all() {
                    assert!(menu.targets.iter().any(|t| t.1 == Hit::Filter(filter)));
                }
                for &(_, hit) in &menu.targets {
                    if let Hit::Toggle(i) = hit {
                        assert!(menu.targets.iter().any(|t| t.1 == Hit::Favorite(i)));
                        assert_eq!(
                            menu.targets.iter().any(|t| t.1 == Hit::Configure(i)),
                            !i.parameters().is_empty()
                        );
                        if !seen.contains(&i) {
                            seen.push(i);
                        }
                    }
                }
                if menu.first + menu.capacity >= menu.total {
                    break;
                }
                lib.act(Hit::Page(1), &mut chosen, menu.capacity);
                assert!(lib.first > menu.first);
            }
            assert_eq!(seen, Indicator::MENU);
            lib.input("stoch", &chosen);
            check_targets(&layout(&lib, &chosen));
            lib.act(Hit::Configure(study), &mut chosen, 1);
            let editor = layout(&lib, &chosen);
            check_targets(&editor);
            for hit in [
                Hit::Back,
                Hit::Field(3),
                Hit::Adjust(3, 1),
                Hit::Reset,
                Hit::Apply,
                Hit::AddAnother,
            ] {
                assert!(editor.targets.iter().any(|t| t.1 == hit));
            }
        }
    }
    for (w, h) in [(0, 0), (200, 500), (600, 150)] {
        assert!(IndicatorMenuLayout::new(w, h, 1., METRICS, &[], &Library::default()).is_none());
    }
}

#[test]
fn notices_explain_unavailable_values_without_changing_the_selection() {
    let chosen = [Rsi(14), Adx(14), Adx(20)];
    let lib = Library::default();
    let menu = IndicatorMenuLayout::new(900, 750, 1., METRICS, &chosen, &lib)
        .unwrap()
        .with_chart(1, crate::BarSize::D1, false);
    assert_eq!(menu.notice(Rsi(14)), None);
    assert!(menu.notice(Adx(14)).unwrap().contains("Legende"));
    assert_eq!(menu.notice(Adx(20)), menu.notice(Adx(14)));
    assert!(menu.notice(Vwap).unwrap().contains("Intraday"));
    assert!(menu.notice(YearlyOpen).unwrap().contains("Live"));
    assert_eq!(menu.chosen, chosen);
}

/// Der Schalter entfernt alle Varianten. Auch die flachste Zeile sagt
/// deshalb, wie viele es sind (Codex Gestaltung R1).
#[test]
fn small_rows_still_show_how_many_variants_a_switch_removes() {
    let chosen = [Sma(50), Sma(200)];
    let mut lib = Library::default();
    lib.input("sma", &chosen);
    for (w, h) in [(340, 228), (600, 300), (741, 360), (1200, 800)] {
        let menu = IndicatorMenuLayout::new(w, h, 1., METRICS, &chosen, &lib).unwrap();
        let mut scene = Scene::default();
        indicator_menu_scene(&menu, None, &mut scene);
        let count = scene.all_labels().find(|l| l.text.contains("2 Varianten"));
        let shown: Vec<_> = scene.all_labels().map(|l| &l.text).collect();
        assert!(count.is_some(), "{w}×{h}: {shown:?}");
    }
}

#[test]
fn the_library_covers_the_chart_in_its_own_layer() {
    let chosen = [Sma(50), Sma(200)];
    let mut lib = Library::default();
    for (filter, expected) in [
        (Filter::All, "2 Varianten"),
        (Filter::Favorites, "Noch keine Favoriten"),
    ] {
        lib.filter = filter;
        let menu = IndicatorMenuLayout::new(1152, 800, 1., METRICS, &chosen, &lib).unwrap();
        let mut scene = Scene::default();
        indicator_menu_scene(&menu, None, &mut scene);
        assert!(scene.labels.is_empty() && scene.overlays.is_empty());
        assert_eq!(scene.layers.len(), 1);
        assert!(scene.all_labels().any(|l| l.text == expected));
        assert!(!scene.layers[0].ui_strokes.is_empty());
    }
}
