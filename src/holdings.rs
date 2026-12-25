//! Tables of holdings, of a fund or of an investment firm: moving through them,
//! filtering them, and turning them into a list of stocks.
//!
//! Both kinds of table start with the columns name, ticker and percent, and
//! have the largest holding first.

// ratatui: keys, and `ListState` for the selection and scroll position.
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent},
    widgets::ListState,
};

use crate::{
    api::Symbol,
    lists::{Content, List, ListedStock},
    nav::{SearchBox, SearchKey, list_key},
    pattern::Pattern,
    report::Table,
};

/// The most stocks to put in a list. Some firms hold thousands.
pub const LIST_LIMIT: usize = 100;

/// Where the user is in a table of holdings, and what part of it they see.
#[derive(Default)]
pub struct Holdings {
    /// Selection among the rows that match the filter.
    pub state: ListState,
    pub filter: SearchBox,
    /// Whether keys go into the filter.
    pub typing: bool,
}

impl Holdings {
    /// Starts at the top of another table, filtered by these words.
    pub fn restart(&mut self, filter: &str) {
        *self = Self::default();
        self.filter.query = filter.into();
        self.state.select(Some(0));
    }

    /// The rows whose name matches the filter, or whose ticker starts with it.
    /// Gives their positions in the table, so that no text is copied.
    pub fn rows(&self, table: &Table) -> Vec<usize> {
        let wanted = self.filter.query.trim().to_lowercase();
        let pattern = Pattern::new(&wanted);
        let matches =
            |row: &[String]| pattern.matches(&row[0]) || row[1].to_lowercase().starts_with(&wanted);
        (0..table.rows.len())
            .filter(|&i| wanted.is_empty() || matches(&table.rows[i]))
            .collect()
    }

    /// Handles a key while the user types a filter.
    pub fn on_filter_key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Esc {
            self.filter.query.clear();
            self.typing = false;
        } else {
            self.typing = matches!(self.filter.on_key(key), SearchKey::Edited);
        }
        self.state = ListState::default().with_selected(Some(0));
    }

    /// Handles a key in the table. Returns whether it used the key.
    pub fn on_key(&mut self, code: KeyCode, table: Option<&Table>, page: usize) -> bool {
        match code {
            KeyCode::Char('f') => self.typing = true,
            KeyCode::Esc if !self.filter.query.is_empty() => self.restart(""),
            _ => {
                let count = table.map_or(0, |table| self.rows(table).len());
                return list_key(&mut self.state, count, page, code);
            }
        }
        true
    }
}

/// The largest stocks and funds in a table as a list for the Stocks tab. None of
/// them is plotted, as each would take a request to Tiingo. Leaves out options,
/// bonds, and what has been sold. `None` if nothing is left.
pub fn to_list(table: &Table, name: &str, description: String) -> Option<List> {
    let column = |name: &str| table.columns.iter().position(|c| c == name);
    let (kind, change, security) = (column("type"), column("change"), column("security"));
    let mut stocks: Vec<ListedStock> = Vec::new();
    for row in &table.rows {
        let text = |column: Option<usize>| column.map_or("", |c| row[c].as_str());
        // Tiingo writes BRK-B where others have BRK.B.
        let id = row[1].replace(['.', '/'], "-").to_uppercase();
        let is_other = matches!(text(kind), "Put" | "Call" | "Bonds") || text(change) == "sold";
        if id.is_empty() || is_other || stocks.iter().any(|s| s.symbol.id == id) {
            continue;
        }
        let is_fund = text(security) == "ETF" || text(kind) == "Other funds";
        stocks.push(ListedStock {
            symbol: Symbol {
                id,
                name: row[0].clone(),
                kind: if is_fund { "ETF" } else { "Equity" }.into(),
                region: "United States".into(),
                currency: "USD".into(),
            },
            plotted: false,
        });
        if stocks.len() == LIST_LIMIT {
            break;
        }
    }
    (!stocks.is_empty()).then(|| List {
        name: name.into(),
        description,
        ..List::unnamed(Content::Stocks(stocks))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small 13F table: name, ticker, percent, change, type and security.
    fn table() -> Table {
        let rows = [
            "APPLE INC,AAPL,40,5,Shares,Equity",
            "APPLE INC,AAPL,30,new,Put,Equity",
            "BERKSHIRE HATHAWAY INC,BRK.B,20,0,Shares,Equity",
            "SPDR S&P 500,SPY,10,0,Shares,ETF",
            "NIKE INC,NKE,0,sold,Shares,Equity",
        ];
        let split = |line: &str| line.split(',').map(String::from).collect();
        Table {
            columns: split("name,ticker,percent,change,type,security"),
            rows: rows.iter().map(|row| split(row)).collect(),
        }
    }

    /// Finds holdings by a part of the name, or by the start of the ticker.
    #[test]
    fn filter_by_name_or_ticker() {
        let mut holdings = Holdings::default();
        assert_eq!(holdings.rows(&table()).len(), 5);
        holdings.restart("aap");
        assert_eq!(holdings.rows(&table()), [0, 1]);
        holdings.restart("hathaway");
        assert_eq!(holdings.rows(&table()), [2]);
        holdings.on_key(KeyCode::Esc, Some(&table()), 5);
        assert_eq!(holdings.rows(&table()).len(), 5);
    }

    /// Each stock once, without options and what was sold.
    #[test]
    fn a_list_has_only_what_can_be_plotted() {
        let list = to_list(&table(), "Firm", String::new()).unwrap();
        let Content::Stocks(stocks) = list.content else {
            panic!()
        };
        let ids = stocks.iter().map(|s| (&*s.symbol.id, &*s.symbol.kind));
        let ids: Vec<_> = ids.collect();
        assert_eq!(
            ids,
            [("AAPL", "Equity"), ("BRK-B", "Equity"), ("SPY", "ETF")]
        );
        assert!(stocks.iter().all(|s| !s.plotted));
        let empty = Table {
            rows: Vec::new(),
            ..table()
        };
        assert!(to_list(&empty, "Firm", String::new()).is_none());
    }
}
