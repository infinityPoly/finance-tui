//! Lists of FRED series, stock symbols, funds or investment firms, to load all
//! at once.

use serde::{Deserialize, Serialize};

use crate::{
    api::Symbol,
    plot::{Plot, View},
    series::{Range, Scaling},
    store::session::SavedSeries,
};

/// Where a list belongs. The Fundamentals tab shows the same symbols as Stocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Fred,
    Stocks,
    /// Only funds. They are next to the companies in Stocks, but loading such a
    /// list leaves the companies alone.
    Etfs,
    /// Investment firms, for the 13F tab.
    Firms,
}

impl Kind {
    /// The name of the tab, for messages.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Fred => "FRED",
            Kind::Stocks => "Stocks",
            Kind::Etfs => "ETFs",
            Kind::Firms => "13F",
        }
    }

    /// Text such as "3 series" or "1 symbol".
    pub fn count(self, n: usize) -> String {
        match (self, n) {
            (Kind::Fred, _) => format!("{n} series"),
            (Kind::Stocks, 1) => "1 symbol".into(),
            (Kind::Stocks, _) => format!("{n} symbols"),
            (Kind::Etfs, 1) => "1 fund".into(),
            (Kind::Etfs, _) => format!("{n} funds"),
            (Kind::Firms, 1) => "1 firm".into(),
            (Kind::Firms, _) => format!("{n} firms"),
        }
    }
}

/// A stock in a list, and whether loading the list plots it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListedStock {
    pub symbol: Symbol,
    pub plotted: bool,
}

/// What a list holds. Each value of a Rust enum can carry data, so a list is
/// of one kind, never of several.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Content {
    Fred(Vec<SavedSeries>),
    Stocks(Vec<ListedStock>),
    Etfs(Vec<Symbol>),
    Firms(Vec<Symbol>),
}

/// A named set of series, stocks, funds or firms, and how to plot them. This is also the
/// format of the files with lists, as serde turns it into JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct List {
    pub name: String,
    pub description: String,
    pub range: Range,
    pub scaling: Scaling,
    pub view: View,
    pub content: Content,
}

/// One series or symbol of a list, for showing.
/// `'a` is a lifetime: an `Item` borrows its text from a list, so the compiler
/// makes sure that the list outlives it.
pub struct Item<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub plotted: bool,
}

impl List {
    /// A list without a name, for what is not plotted.
    pub fn unnamed(content: Content) -> Self {
        let plot = Plot::default();
        Self {
            name: String::new(),
            description: String::new(),
            range: plot.selected_range,
            scaling: plot.scaling,
            view: plot.view,
            content,
        }
    }

    /// Which tab the list belongs to.
    pub fn kind(&self) -> Kind {
        match self.content {
            Content::Fred(_) => Kind::Fred,
            Content::Stocks(_) => Kind::Stocks,
            Content::Etfs(_) => Kind::Etfs,
            Content::Firms(_) => Kind::Firms,
        }
    }

    /// What is in the list, in one form for all kinds. The items borrow from
    /// the list instead of copying its text.
    pub fn items(&self) -> Vec<Item<'_>> {
        match &self.content {
            Content::Fred(series) => series
                .iter()
                .map(|s| Item {
                    id: &s.meta.id,
                    title: &s.meta.title,
                    plotted: s.visible,
                })
                .collect(),
            Content::Stocks(stocks) => stocks
                .iter()
                .map(|s| Item {
                    id: &s.symbol.id,
                    title: &s.symbol.name,
                    plotted: s.plotted,
                })
                .collect(),
            Content::Etfs(symbols) | Content::Firms(symbols) => symbols
                .iter()
                .map(|s| Item {
                    id: &s.id,
                    title: &s.name,
                    plotted: false,
                })
                .collect(),
        }
    }

    /// Whether both have the same series or symbols, however they are shown.
    pub fn has_same_items(&self, other: &List) -> bool {
        let ids = |list: &List| -> Vec<String> {
            let mut ids: Vec<String> = list.items().iter().map(|i| i.id.into()).collect();
            ids.sort();
            ids
        };
        self.kind() == other.kind() && ids(self) == ids(other)
    }

    /// Compares names without regard to upper and lower case.
    pub fn is_called(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }
}

/// The lists that come with the app.
/// `include_str!` puts the file into the program when it is compiled.
pub fn premade() -> Vec<List> {
    serde_json::from_str(include_str!("premade_lists.json")).expect("checked by a test")
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    /// The file can be read, and no list has duplicates or lacks a description.
    #[test]
    fn premade_lists_are_valid() {
        let lists = premade();
        let names: Vec<_> = lists.iter().map(|l| l.name.as_str()).collect();
        let expected = [
            "Inflation",
            "GDP indicators",
            "GDP components",
            "GDP by sector",
            "GDP growth by sector",
            "Bonds",
            "Vanguard sector ETFs",
        ];
        assert_eq!(names, expected);
        for list in &lists {
            let ids: HashSet<_> = list.items().iter().map(|i| i.id).collect();
            assert_eq!(ids.len(), list.items().len(), "{}", list.name);
            assert!(list.items().iter().any(|i| i.plotted), "{}", list.name);
            assert!(!list.description.is_empty());
        }
        assert_eq!(lists.last().unwrap().items().len(), 11);
    }
}
