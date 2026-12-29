//! Zustand eines Fensters. Die Auswahl der aktiven Zelle bleibt die
//! einzige Quelle für den Haken einer Zeile und für die Liste „Aktiv“.

use crate::indicators::{self, Category, Indicator, MAX_INDICATORS};

/// Die Bits gelten nur im Speicher. In der Benutzerdatei stehen Kürzel,
/// damit die Reihenfolge der Bibliothek sich ändern kann.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Favorites(u64);

impl Favorites {
    fn bit(i: Indicator) -> u64 {
        const { assert!(Indicator::MENU.len() <= u64::BITS as usize) };
        1 << i.catalog_index()
    }

    pub fn contains(self, i: Indicator) -> bool {
        self.0 & Self::bit(i) != 0
    }

    pub fn toggle(&mut self, i: Indicator) {
        self.0 ^= Self::bit(i);
    }

    pub fn parse(text: &str) -> Self {
        let mut out = Self::default();
        for word in text.split(',') {
            if let Some(i) = Indicator::parse(word) {
                out.0 |= Self::bit(i);
            }
        }
        out
    }

    pub fn text(self) -> String {
        Indicator::MENU
            .into_iter()
            .filter(|&i| self.contains(i))
            .map(|i| i.info().code)
            .collect::<Vec<_>>()
            .join(",")
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Favorites,
    Active,
    Category(Category),
}

impl Filter {
    pub fn all() -> impl DoubleEndedIterator<Item = Filter> {
        [Self::All, Self::Favorites, Self::Active]
            .into_iter()
            .chain(Category::ALL.map(Self::Category))
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::All => "Alle",
            Self::Favorites => "Favoriten",
            Self::Active => "Aktiv",
            Self::Category(c) => c.label(),
        }
    }

    pub fn next(self, reverse: bool) -> Self {
        let mut all = Self::all();
        if reverse {
            all.rfind(|&f| f == self);
            all.next_back()
                .unwrap_or_else(|| Self::all().next_back().unwrap())
        } else {
            all.find(|&f| f == self);
            all.next().unwrap_or(Self::All)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Close,
    Filter(Filter),
    Search,
    Clear,
    Favorite(Indicator),
    Toggle(Indicator),
    Configure(Indicator),
    Page(i32),
    Back,
    Field(usize),
    Adjust(usize, i32),
    Reset,
    Apply,
    AddAnother,
}

impl Hit {
    pub fn row(self) -> Option<Indicator> {
        match self {
            Self::Favorite(i) | Self::Toggle(i) | Self::Configure(i) => Some(i),
            _ => None,
        }
    }
}

/// Nur die beiden Änderungen lösen das Speichern durch die App aus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    None,
    Close,
    Indicators,
    Favorites(Favorites),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Editor {
    pub(super) original: Indicator,
    pub(super) fields: Vec<String>,
    pub(super) focus: usize,
    pub(super) selected: bool,
}

impl Editor {
    pub fn new(study: Indicator) -> Option<Self> {
        let fields = study.arguments();
        (!fields.is_empty()).then_some(Self {
            original: study,
            fields,
            focus: 0,
            selected: true,
        })
    }

    pub fn value(&self) -> Option<Indicator> {
        self.original.configured(&self.fields)
    }

    pub fn adjacent_field(&self, reverse: bool) -> usize {
        let count = self.fields.len();
        (self.focus + if reverse { count - 1 } else { 1 }) % count
    }

    pub fn focus(&self) -> usize {
        self.focus
    }

    fn select(&mut self, index: usize) {
        if index < self.fields.len() {
            self.focus = index;
            self.selected = true;
        }
    }

    fn adjust(&mut self, index: usize, delta: i32) {
        let Some(&field) = self.original.parameters().get(index) else {
            return;
        };
        let v = field.parse(&self.fields[index]).unwrap_or(field.value);
        self.fields[index] =
            field.format(v.saturating_add_signed(delta).clamp(field.min, field.max));
        self.select(index);
    }

    fn type_char(&mut self, c: char) {
        if !matches!(c, '0'..='9' | '.' | ',' | '-' | '+' | 'e' | 'E') {
            return;
        }
        let text = &mut self.fields[self.focus];
        if self.selected {
            text.clear();
            self.selected = false;
        }
        // Unzulässige Nachkommastellen nicht still in gültige Zahlen umdeuten.
        if text.len() < 8 {
            text.push(c);
        }
    }

    pub fn error(&self) -> Option<String> {
        for (p, value) in self.original.parameters().iter().zip(&self.fields) {
            if p.parse(value).is_none() {
                let precision = match p.decimals {
                    0 => " · ganze Zahl",
                    1 => " · max. 1 Nachkommastelle",
                    _ => " · max. 2 Nachkommastellen",
                };
                return Some(format!(
                    "{} {} bis {}{}",
                    p.name,
                    p.format(p.min),
                    p.format(p.max),
                    precision
                ));
            }
        }
        self.value().is_none().then(|| match self.original {
            Indicator::ParabolicSar(..) => "Schritt darf das Maximum nicht überschreiten".into(),
            Indicator::Macd(..) => "Schnell muss kleiner als Langsam sein".into(),
            _ => "Parameter prüfen".into(),
        })
    }
}

/// Suche, Filter und Bearbeitung sind flüchtig. Favoriten gelten für alle
/// Fenster, die gewählten Indikatoren dagegen nur für die aktive Zelle.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Library {
    pub favorites: Favorites,
    pub query: String,
    pub filter: Filter,
    pub mark: Option<Indicator>,
    pub first: usize,
    pub editor: Option<Editor>,
    pub note: Option<&'static str>,
}

fn normalized(text: &str) -> String {
    text.to_lowercase()
        .replace('ä', "ae")
        .replace('ö', "oe")
        .replace('ü', "ue")
        .replace('ß', "ss")
        .replace('−', "-")
}

fn matches(i: Indicator, words: &[&str]) -> bool {
    if words.is_empty() {
        return true;
    }
    // Maustests und Zeichnung greifen pro Frame auf dieselbe Suche zu.
    // Die Texte aller Arten nur einmal normalisieren.
    static TEXTS: std::sync::LazyLock<[String; Indicator::MENU.len()]> =
        std::sync::LazyLock::new(|| {
            Indicator::MENU.map(|study| {
                let m = study.info();
                normalized(&format!(
                    "{} {} {} {} {} {} {}",
                    m.code,
                    m.short,
                    m.title,
                    m.description,
                    m.category.label(),
                    m.aliases.join(" "),
                    study.search_terms()
                ))
            })
        });
    let text = &TEXTS[i.catalog_index()];
    words.iter().all(|word| text.contains(word))
}

const LIMIT: &str = "Alle Plätze belegt · erst einen entfernen";

impl Library {
    /// Auch ein zweites Fenster kann den zuletzt markierten Favoriten entfernen.
    pub fn set_favorites(&mut self, favorites: Favorites) {
        self.favorites = favorites;
        if self.filter == Filter::Favorites && self.mark.is_some_and(|i| !favorites.contains(i)) {
            self.mark = None;
        }
    }

    pub fn count(&self, filter: Filter, chosen: &[Indicator]) -> usize {
        match filter {
            Filter::All => Indicator::MENU.len(),
            Filter::Favorites => self.favorites.0.count_ones() as usize,
            Filter::Active => chosen.len(),
            Filter::Category(c) => Indicator::MENU
                .iter()
                .filter(|i| i.info().category == c)
                .count(),
        }
    }

    /// Im Katalog vertritt die erste gewählte Variante ihre Art. „Aktiv“
    /// zeigt jede Variante einzeln. Eine Eingabe mit eigenen Zahlen
    /// bezeichnet immer genau diese Variante, auch wenn schon andere laufen.
    pub fn results(&self, chosen: &[Indicator]) -> Vec<Indicator> {
        let query = self.query.trim().trim_start_matches('/').trim();
        let wanted = |i: Indicator| match self.filter {
            Filter::All => true,
            Filter::Favorites => self.favorites.contains(i),
            Filter::Active => chosen.contains(&i),
            Filter::Category(category) => i.info().category == category,
        };
        if query.chars().any(|c| c.is_ascii_digit()) {
            return Indicator::parse(query)
                .filter(|&i| wanted(i))
                .into_iter()
                .collect();
        }
        let text = normalized(query);
        let words = text.split_whitespace().collect::<Vec<_>>();
        let mut entries: Vec<_> = if self.filter == Filter::Active {
            chosen
                .iter()
                .copied()
                .filter(|&i| matches(i, &words))
                .collect()
        } else {
            Indicator::MENU
                .into_iter()
                .filter(|&i| wanted(i) && matches(i, &words))
                .map(|i| chosen.iter().copied().find(|c| c.same_kind(i)).unwrap_or(i))
                .collect()
        };
        // „EMA“ vor „DEMA“, „RSI“ vor „StochRSI“.
        if let Some(exact) = Indicator::parse(query) {
            entries.sort_by_key(|i| !i.same_kind(exact));
        }
        entries
    }

    /// Aktive Varianten, für die die Zeile von `i` gemeinsam steht. Unter
    /// „Aktiv“ und nach getippten Zahlen steht jede Zeile für sich.
    pub(super) fn variants(&self, chosen: &[Indicator], i: Indicator) -> usize {
        if self.filter == Filter::Active || self.query.chars().any(|c| c.is_ascii_digit()) {
            return usize::from(chosen.contains(&i));
        }
        chosen.iter().filter(|c| c.same_kind(i)).count()
    }

    fn refilter(&mut self, chosen: &[Indicator]) {
        self.first = 0;
        self.note = None;
        self.mark = if self.query.trim().is_empty() {
            None
        } else {
            self.results(chosen).first().copied()
        };
    }

    pub fn input(&mut self, text: &str, chosen: &[Indicator]) {
        self.note = None;
        if let Some(e) = &mut self.editor {
            for c in text.chars() {
                e.type_char(c);
            }
        } else {
            for c in text.chars().filter(|c| !c.is_control()) {
                if self.query.chars().count() < 64 {
                    self.query.push(c);
                }
            }
            self.refilter(chosen);
        }
    }

    pub fn backspace(&mut self, chosen: &[Indicator]) {
        self.note = None;
        if let Some(e) = &mut self.editor {
            if e.selected {
                e.fields[e.focus].clear();
                e.selected = false;
            } else {
                e.fields[e.focus].pop();
            }
        } else {
            self.query.pop();
            self.refilter(chosen);
        }
    }

    pub fn move_mark(&mut self, chosen: &[Indicator], delta: i32, capacity: usize) {
        let rows = self.results(chosen);
        let last = rows.len().saturating_sub(1);
        let at = self.mark.and_then(|m| rows.iter().position(|&i| i == m));
        let pos = match (delta, at) {
            (i32::MIN, _) => 0,
            (i32::MAX, _) => last,
            (_, Some(p)) => p.saturating_add_signed(delta as isize).min(last),
            (-1, None) if self.first == 0 => last,
            (-1, None) => self.start(&rows, capacity).saturating_sub(1),
            _ => self.start(&rows, capacity),
        };
        self.mark = rows.get(pos).copied();
        self.first = self.start(&rows, capacity);
        self.note = None;
    }

    /// Auch nach dem Verkleinern muss eine Tastaturmarkierung sichtbar sein.
    pub fn start(&self, rows: &[Indicator], capacity: usize) -> usize {
        let first = self.first.min(rows.len().saturating_sub(capacity));
        if let Some(pos) = self.mark.and_then(|m| rows.iter().position(|&i| i == m)) {
            first.clamp((pos + 1).saturating_sub(capacity.max(1)), pos)
        } else {
            first
        }
    }

    pub fn scroll(&mut self, chosen: &[Indicator], delta: i32, capacity: usize) {
        if self.editor.is_some() || delta == 0 {
            return;
        }
        let rows = self.results(chosen);
        self.first = self
            .start(&rows, capacity)
            .saturating_add_signed(delta as isize)
            .min(rows.len().saturating_sub(capacity));
        self.mark = None;
        self.note = None;
    }

    pub fn act(&mut self, hit: Hit, chosen: &mut Vec<Indicator>, capacity: usize) -> Effect {
        self.note = None;
        match hit {
            Hit::Close => return Effect::Close,
            Hit::Filter(f) => {
                self.filter = f;
                // Die gesamte Auswahl bleibt mit einem Klick erreichbar,
                // auch nach einer Eingabe mit eigenen Zahlen.
                if matches!(f, Filter::Active | Filter::Favorites | Filter::All) {
                    self.query.clear();
                }
                self.refilter(chosen);
            }
            Hit::Clear => {
                self.query.clear();
                self.refilter(chosen);
            }
            Hit::Search => {}
            Hit::Page(direction) => {
                self.scroll(chosen, direction.saturating_mul(capacity as i32), capacity);
                self.mark = self.results(chosen).get(self.first).copied();
            }
            Hit::Favorite(i) => {
                let mut favorites = self.favorites;
                favorites.toggle(i);
                self.set_favorites(favorites);
                return Effect::Favorites(self.favorites);
            }
            Hit::Toggle(i) => {
                // Steht die Zeile für mehrere Varianten, schaltet sie alle aus.
                let changed = if self.variants(chosen, i) > 1 {
                    indicators::toggle_kind(chosen, i)
                } else {
                    indicators::toggle(chosen, i)
                };
                if !changed {
                    self.note = Some(LIMIT);
                    return Effect::None;
                }
                self.mark = self.results(chosen).into_iter().find(|&entry| entry == i);
                return Effect::Indicators;
            }
            Hit::Configure(i) => self.editor = Editor::new(i),
            Hit::Back => self.editor = None,
            Hit::Field(index) => {
                if let Some(e) = &mut self.editor {
                    e.select(index);
                }
            }
            Hit::Adjust(index, delta) => {
                if let Some(e) = &mut self.editor {
                    e.adjust(index, delta);
                }
            }
            Hit::Reset => {
                if let Some(e) = &mut self.editor {
                    e.fields = e.original.standard().arguments();
                    e.select(0);
                }
            }
            Hit::Apply | Hit::AddAnother => {
                let Some(e) = &self.editor else {
                    return Effect::None;
                };
                let Some(new) = e.value() else {
                    return Effect::None;
                };
                let replace = chosen
                    .iter()
                    .position(|&i| i == e.original)
                    .filter(|_| hit == Hit::Apply);
                if new == e.original && replace.is_some() {
                    self.editor = None;
                    return Effect::None;
                }
                if chosen.contains(&new) {
                    self.note = Some("Diese Einstellung ist bereits aktiv");
                    return Effect::None;
                }
                if let Some(index) = replace {
                    chosen[index] = new;
                } else if chosen.len() < MAX_INDICATORS {
                    chosen.push(new);
                } else {
                    self.note = Some(LIMIT);
                    return Effect::None;
                }
                self.editor = None;
                if self.query.chars().any(|c| c.is_ascii_digit()) {
                    self.query = new.command();
                }
                let rows = self.results(chosen);
                self.mark = if rows.contains(&new) {
                    Some(new)
                } else {
                    rows.into_iter().find(|i| i.same_kind(new))
                };
                return Effect::Indicators;
            }
        }
        Effect::None
    }
}
