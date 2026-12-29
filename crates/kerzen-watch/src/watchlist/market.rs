//! Gemeinsame Reihenfolge für Seitenleiste, Tastatur und Marktübersicht.
//! Filter und Sortierung verändern keine Abos und keine manuelle Reihenfolge.
use super::*;
use kw_ib::prefetch::market::{Data, Update};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Column {
    Symbol,
    Price,
    Day,
    Spark,
    Week,
    Month,
    Year,
    High,
}
impl Column {
    pub const EXTRA: [Self; 5] = [Self::Spark, Self::Week, Self::Month, Self::Year, Self::High];
    pub fn label(self) -> &'static str {
        match self {
            Self::Symbol => "Symbol",
            Self::Price => "Kurs",
            Self::Day => "Tag",
            Self::Week => "1 Woche",
            Self::Month => "1 Monat",
            Self::Year => "1 Jahr",
            Self::High => "52W-Hoch",
            Self::Spark => "Verlauf",
        }
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Filter {
    #[default]
    All,
    Up,
    Down,
    Held,
}
impl Filter {
    pub const ALL: [Self; 4] = [Self::All, Self::Up, Self::Down, Self::Held];
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "Alle",
            Self::Up => "Gewinner",
            Self::Down => "Verlierer",
            Self::Held => "Depot",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct View {
    pub sort: Option<Column>,
    pub descending: bool,
    pub filter: Filter,
    pub visible: [bool; 5],
}
impl Default for View {
    fn default() -> Self {
        Self {
            sort: None,
            descending: false,
            filter: Filter::All,
            visible: [true; 5],
        }
    }
}
impl View {
    pub fn is_ordered(&self) -> bool {
        self.sort.is_none() && self.filter == Filter::All
    }
    pub fn sort_by(&mut self, col: Column) {
        let first = col != Column::Symbol;
        if self.sort == Some(col) {
            if self.descending != first {
                self.sort = None;
                self.descending = false;
            } else {
                self.descending = !first;
            }
        } else {
            self.sort = Some(col);
            self.descending = first;
        }
    }
    pub fn shown(&self, col: Column) -> bool {
        Column::EXTRA
            .iter()
            .position(|c| *c == col)
            .is_none_or(|k| self.visible[k])
    }
    pub fn toggle(&mut self, col: Column) {
        if let Some(i) = Column::EXTRA.iter().position(|c| *c == col) {
            self.visible[i] = !self.visible[i];
            if self.sort == Some(col) {
                self.sort = None;
            }
        }
    }
}

#[derive(Default, Debug, Clone, PartialEq)]
pub(super) struct Stats {
    contract: i64,
    reference: [Option<f64>; 4],
    spark: Vec<f64>,
}

pub struct Row<'a> {
    pub label: SidebarRow,
    pub price: Option<f64>,
    pub day: Option<f64>,
    pub spark: &'a [f64],
    pub extra: [Option<f64>; 4],
}
impl Row<'_> {
    pub fn value(&self, col: Column) -> Option<f64> {
        match col {
            Column::Price => self.price,
            Column::Day => self.day,
            Column::Week => self.extra[0],
            Column::Month => self.extra[1],
            Column::Year => self.extra[2],
            Column::High => self.extra[3],
            _ => None,
        }
        .filter(|x| x.is_finite())
    }
}
impl Watchlist {
    /// Nur einzeln sichtbare Instrumente benötigen zusätzliche Historien.
    /// Die einzelnen Ticker einer reinen Formel haben keine eigene Zeile.
    pub fn market_list(&self) -> Vec<Listed> {
        let keys: Vec<_> = self.items().into_iter().map(Item::key).collect();
        self.listed()
            .into_iter()
            .filter(|l| keys.contains(&l.key))
            .collect()
    }

    pub fn update_stats(&mut self, update: Update) {
        let s = self.stats.entry(update.key).or_default();
        if s.contract != update.series.con_id {
            *s = Stats {
                contract: update.series.con_id,
                ..Stats::default()
            };
        }
        match update.data {
            Data::Daily(values) => s.reference = values,
            Data::Session(values) => s.spark = values,
        }
    }

    pub fn market_row(&self, slot: Slot) -> Option<Row<'_>> {
        let item = self.item_at(slot)?;
        let key = item.key();
        let depot = matches!(slot, Slot::Item(GroupId::Depot, _));
        let mut label = self.row(item, None, depot);
        if let Slot::Item(GroupId::Depot, k) = slot {
            label.symbol = self.depot_label(&self.depot[k]);
        }
        label.held |= depot;
        let formula = item.formula();
        let computed = formula
            .as_ref()
            .and_then(|f| formula_quote(f, &self.quotes));
        let q = computed
            .as_ref()
            .or_else(|| self.quotes.iter().find(|q| q.key == key));
        let weekend = self.weekend_quote(&key);
        let (price, day) = if label.stale {
            (None, None)
        } else if let Some(w) = weekend {
            (Some(w.price), Some(w.change_percent))
        } else if let Some(q) = q.filter(|q| q.status == QuoteStatus::Live && !q.delayed) {
            let pct = formula
                .as_ref()
                .is_none_or(|f| !f.text().contains('-') && q.quote.last.is_some_and(|p| p > 0.));
            (
                q.quote.last,
                pct.then(|| q.quote.change_percent()).flatten(),
            )
        } else {
            (None, None)
        };
        let mut extra = [None; 4];
        let mut spark: &[f64] = &[];
        if let Some(s) = self.stats.get(&key)
            && q.and_then(|row| row.con_id) == Some(s.contract)
            && let Some(p) = price
            && formula.is_none()
        {
            for (i, b) in s.reference.iter().enumerate() {
                if let Some(base) = b.filter(|v| *v > 0.) {
                    let base = if i == 3 && weekend.is_none() {
                        base.max(p)
                    } else {
                        base
                    };
                    extra[i] = Some((p - base) / base * 100.);
                }
            }
            if weekend.is_none() {
                spark = &s.spark;
            }
        }
        Some(Row {
            label,
            price,
            day,
            spark,
            extra,
        })
    }

    pub fn slots(&self) -> Vec<Slot> {
        let mut slots = self.unsorted_slots();
        if self.view.is_ordered() {
            return slots;
        }
        let v = &self.view;
        let mut projected = Vec::with_capacity(slots.len());
        // Sortiert stabile Indizes innerhalb jeder Gruppe. Fehlende Preise
        // und nicht vergleichbare Prozentwerte bleiben in beiden Richtungen hinten.
        for group in slots.chunk_by_mut(|_, right| !matches!(right, Slot::Header(_))) {
            let (header, items) = group.split_at_mut(1);
            let mut rows: Vec<_> = items
                .iter()
                .filter_map(|&slot| {
                    let r = self.market_row(slot)?;
                    let keep = match v.filter {
                        Filter::All => true,
                        Filter::Held => r.label.held,
                        Filter::Up => r.label.direction == Direction::Up && !r.label.stale,
                        Filter::Down => r.label.direction == Direction::Down && !r.label.stale,
                    };
                    keep.then_some((slot, r))
                })
                .collect();
            if let Some(col) = v.sort {
                rows.sort_by(|(_, a), (_, b)| {
                    let cmp = if col == Column::Symbol {
                        a.label.symbol.cmp(&b.label.symbol)
                    } else {
                        match (a.value(col), b.value(col)) {
                            (Some(x), Some(y)) => x.total_cmp(&y),
                            (None, Some(_)) => return Ordering::Greater,
                            (Some(_), None) => return Ordering::Less,
                            _ => Ordering::Equal,
                        }
                    };
                    if v.descending { cmp.reverse() } else { cmp }
                });
            }
            if !rows.is_empty() || v.filter == Filter::All || items.is_empty() {
                projected.extend_from_slice(header);
                projected.extend(rows.into_iter().map(|(slot, _)| slot));
            }
        }
        projected
    }

    /// Gruppen wandern an die Position der Zielgruppe. Ein Symbol auf
    /// dem Gruppenkopf landet am Ende der Gruppe, sonst am Zielindex.
    pub fn move_slot(&mut self, from: Slot, to: Slot) -> bool {
        if !self.view.is_ordered() || from == to {
            return false;
        }
        let dest = match to {
            Slot::Header(GroupId::User(g)) | Slot::Item(GroupId::User(g), _)
                if g < self.groups.len() =>
            {
                g
            }
            _ => return false,
        };
        let active = self.groups.get(self.active).map(|g| g.name.clone());
        match from {
            Slot::Header(GroupId::User(src)) if src < self.groups.len() && src != dest => {
                let g = self.groups.remove(src);
                self.groups.insert(dest, g);
            }
            Slot::Item(GroupId::User(src), index) => {
                let Some(item) = self.item_at(from).cloned() else {
                    return false;
                };
                if src != dest && self.groups[dest].items.contains(&item) {
                    return false;
                }
                let at = match to {
                    Slot::Item(_, k) => k,
                    Slot::Header(_) => usize::MAX,
                };
                self.groups[src].items.remove(index);
                let items = &mut self.groups[dest].items;
                items.insert(at.min(items.len()), item);
                if self.groups[src].items.is_empty() && src != dest {
                    self.groups.remove(src);
                }
            }
            _ => return false,
        }
        self.active = self
            .groups
            .iter()
            .position(|g| Some(&g.name) == active.as_ref())
            .unwrap_or_else(|| self.active.min(self.groups.len() - 1));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn quote(k: &str, p: f64, prev: f64) -> QuoteRow {
        QuoteRow {
            key: k.into(),
            quote: Quote {
                last: Some(p),
                close: Some(prev),
            },
            min_tick: Some(0.01),
            status: QuoteStatus::Live,
            stale: false,
            delayed: false,
            name: None,
            unknown: false,
            premarket: false,
            last_ticks: vec![],
            con_id: Some(1),
            generation: 1,
        }
    }
    fn symbols(w: &Watchlist) -> Vec<String> {
        w.slots()
            .into_iter()
            .filter_map(|s| w.item_at(s).map(Item::key))
            .collect()
    }
    #[test]
    fn sorts_numerically_per_group_missing_last_and_preserves_subscriptions() {
        let mut w = Watchlist::parse("[Liste]\nMISS\nAAA\nBBB\n[Zwei]\nCCC\n");
        w.set_quotes(vec![
            quote("AAA", 9., 10.),
            quote("BBB", 102., 100.),
            quote("CCC", 999., 900.),
        ]);
        let listed = w.listed();
        w.view.sort_by(Column::Day);
        assert_eq!(symbols(&w), ["BBB", "AAA", "MISS", "CCC"]);
        assert_eq!(w.step(None, true).unwrap().key(), "BBB");
        w.view.sort_by(Column::Day);
        assert_eq!(symbols(&w), ["AAA", "BBB", "MISS", "CCC"]);
        w.view.sort_by(Column::Day);
        assert_eq!(symbols(&w), ["MISS", "AAA", "BBB", "CCC"]);
        w.view.filter = Filter::Up;
        assert_eq!(symbols(&w), ["BBB", "CCC"]);
        assert!(matches!(&w.entries(None)[0], SidebarEntry::Header(h) if h.count == 1));
        w.view.filter = Filter::Down;
        assert_eq!(symbols(&w), ["AAA"]);
        w.view.filter = Filter::Held;
        w.set_held(vec!["BBB".into()]);
        assert_eq!(symbols(&w), ["BBB"]);
        assert_eq!(w.listed(), listed);
        w.view.toggle(Column::Week);
        let loaded = Watchlist::parse(&w.to_text());
        assert_eq!(w.view, loaded.view);
        assert_eq!(w.groups(), loaded.groups());
    }
    #[test]
    fn reorder_respects_duplicates_depot_and_active_group() {
        let mut w = Watchlist::parse("[Eins]\nAAA\nBBB\n[Zwei] aktiv\nAAA\nCCC\n");
        let (a, b) = (GroupId::User(0), GroupId::User(1));
        assert!(!w.move_slot(Slot::Item(a, 0), Slot::Header(b)));
        assert!(!w.move_slot(Slot::Item(a, 1), Slot::Header(GroupId::Depot)));
        assert!(w.move_slot(Slot::Item(a, 1), Slot::Header(b)));
        assert!(w.move_slot(Slot::Header(a), Slot::Header(b)));
        assert_eq!(w.active(), 0);
        assert_eq!(symbols(&w), ["AAA", "CCC", "BBB", "AAA"]);
        assert_eq!(Watchlist::parse(&w.to_text()).groups(), w.groups());
    }
    #[test]
    fn series_belong_to_the_quoted_contract_after_a_roll() {
        let mut w = Watchlist::parse("AAA\n=AAA-BBB\n");
        assert_eq!(w.market_list().len(), 1);
        let slot = Slot::Item(GroupId::User(0), 0);
        let mut row = quote("AAA", 120., 100.);
        w.set_quotes(vec![row.clone()]);
        w.stats.insert(
            "AAA".to_owned(),
            Stats {
                contract: 1,
                reference: [Some(100.), None, None, Some(150.)],
                spark: vec![111., 120.],
            },
        );
        let r = w.market_row(slot).unwrap();
        assert_eq!(r.value(Column::Week), Some(20.));
        assert_eq!(r.value(Column::High), Some(-20.));
        assert_eq!(r.spark, [111., 120.]);
        row.con_id = Some(2);
        w.set_quotes(vec![row]);
        let r = w.market_row(slot).unwrap();
        assert_eq!(r.extra, [None; 4]);
        assert!(r.spark.is_empty());
    }
    #[test]
    fn formulas_do_not_rank_absolute_spreads_as_percentage_changes() {
        let mut w = Watchlist::parse("=AAA-BBB\n=AAA/BBB\nCCC\n");
        let mut delayed = quote("CCC", 999., 1.);
        delayed.delayed = true;
        w.set_quotes(vec![
            quote("AAA", 110., 100.),
            quote("BBB", 50., 50.),
            delayed,
        ]);
        w.view.sort_by(Column::Day);
        assert_eq!(symbols(&w), ["AAA/BBB", "AAA-BBB", "CCC"]);
        assert_eq!(w.alarm_quote("CCC", true).price, None);
    }
}
