//! Die Bibliothek ändert nur die Auswahl der aktiven Zelle. Weder ihre
//! Suche noch die Parameter gehen an die Tickersuche oder die Watchlist.

use super::*;
use winit::event::MouseScrollDelta;

impl ChartWindow {
    pub(super) fn toggle_library(&mut self, settings: &Settings) {
        if self.close_indicator_menu()
            || !self.has_chrome()
            || self.pressed.is_some()
            || self.drag_drawing.is_some()
            || self.is_price_dragging()
        {
            return;
        }
        self.indicators_open = true;
        self.library.set_favorites(settings.indicator_favorites);
        if self.gfx.is_some() && self.indicator_menu(self.topbar().as_ref()).is_none() {
            self.close_indicator_menu();
            return;
        }
        self.settings_open = false;
        self.layout_open = false;
        self.close_chart_style_menu();
        self.close_context_menu();
        self.entry.cancel();
        self.price_axis_click = None;
        self.want_frame();
    }

    pub(super) fn library_action(
        &mut self,
        hit: LibraryHit,
        capacity: usize,
    ) -> Option<ListAction> {
        let mut list = self.current().indicators.list();
        self.library_wheel = 0.0;
        self.hover_indicator = None;
        self.want_frame();
        match self.library.act(hit, &mut list, capacity) {
            LibraryEffect::Indicators => self
                .set_indicators(self.active, &list)
                .then_some(ListAction::Indicators),
            LibraryEffect::Favorites(f) => Some(ListAction::IndicatorFavorites(f)),
            LibraryEffect::Close => {
                self.close_indicator_menu();
                None
            }
            LibraryEffect::None => None,
        }
    }

    pub(super) fn library_scroll(
        &mut self,
        delta: &MouseScrollDelta,
        layout: &IndicatorMenuLayout,
    ) {
        self.library_wheel -= match delta {
            MouseScrollDelta::LineDelta(_, y) => f64::from(*y),
            MouseScrollDelta::PixelDelta(p) => p.y / layout.row_pixels(),
        };
        let rows = self.library_wheel.trunc();
        self.library_wheel -= rows;
        if rows != 0.0 {
            self.hover_indicator = None;
            let chosen = self.current().indicators.list();
            self.library.scroll(&chosen, rows as i32, layout.capacity);
            self.want_frame();
        }
    }

    pub(super) fn library_key(&mut self, key: &Key, repeat: bool) -> Option<ListAction> {
        use LibraryHit as Hit;
        use NamedKey::*;
        if repeat && matches!(key, Key::Named(Enter | Escape)) {
            return None;
        }
        let capacity = self
            .indicator_menu(self.topbar().as_ref())
            .map_or(8, |l| l.capacity);
        let chosen = self.current().indicators.list();
        self.hover_indicator = None;
        self.library_wheel = 0.0;
        self.want_frame();
        let reverse = self.modifiers.shift_key();
        let hit = if let Some(editor) = &self.library.editor {
            let at = editor.focus();
            match key {
                Key::Named(Escape) => Some(Hit::Back),
                Key::Named(Enter) => Some(if reverse { Hit::AddAnother } else { Hit::Apply }),
                Key::Named(ArrowUp) => Some(Hit::Adjust(at, 1)),
                Key::Named(ArrowDown) => Some(Hit::Adjust(at, -1)),
                Key::Named(Tab | ArrowLeft | ArrowRight) => {
                    let back =
                        *key == Key::Named(ArrowLeft) || (reverse && *key == Key::Named(Tab));
                    Some(Hit::Field(editor.adjacent_field(back)))
                }
                Key::Named(Backspace | Delete) => {
                    self.library.backspace(&chosen);
                    None
                }
                Key::Character(text) => {
                    self.library.input(text, &chosen);
                    None
                }
                _ => None,
            }
        } else {
            match key {
                Key::Named(Escape) => Some(Hit::Close),
                Key::Named(ArrowDown | ArrowUp | Home | End) => {
                    let delta = match key {
                        Key::Named(ArrowUp) => -1,
                        Key::Named(Home) => i32::MIN,
                        Key::Named(End) => i32::MAX,
                        _ => 1,
                    };
                    self.library.move_mark(&chosen, delta, capacity);
                    None
                }
                Key::Named(PageDown) => Some(Hit::Page(1)),
                Key::Named(PageUp) => Some(Hit::Page(-1)),
                Key::Named(Tab) => Some(Hit::Filter(self.library.filter.next(reverse))),
                Key::Named(Enter | ArrowRight) => {
                    let i = self
                        .library
                        .mark
                        .filter(|i| self.library.results(&chosen).contains(i))?;
                    Some(if *key == Key::Named(ArrowRight) {
                        Hit::Configure(i)
                    } else if reverse {
                        Hit::Favorite(i)
                    } else {
                        Hit::Toggle(i)
                    })
                }
                Key::Named(Backspace) => {
                    self.library.backspace(&chosen);
                    None
                }
                Key::Named(Delete) => Some(Hit::Clear),
                Key::Named(Space) => {
                    self.library.input(" ", &chosen);
                    None
                }
                Key::Character(text) => {
                    self.library.input(text, &chosen);
                    None
                }
                _ => None,
            }
        };
        hit.and_then(|h| self.library_action(h, capacity))
    }
}
