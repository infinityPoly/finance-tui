//! The ETFs tab: what a fund costs, pays and holds, and how it works.

// ratatui: keys, positions of the mouse, and `ListState` for selections.
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent},
    layout::Position,
    widgets::ListState,
};

use crate::{
    api::Symbol,
    app::Shared,
    funds,
    holdings::{Holdings, symbol_in, to_list},
    lists::{Content, List},
    nav::{Focus, SearchKey, clamp_selection, cycle, item_at, list_key, move_selection},
    report::{Period, ReportKind, Table},
    reports::{Fetch, Key},
    symbols::Symbols,
    ui::widgets::RESULT_HEIGHT,
};

/// The panels in the order that Tab goes through them.
const ORDER: [Focus; 4] = [Focus::Search, Focus::Results, Focus::List, Focus::Table];

/// What the right side shows about a fund.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Overview,
    Breakdown,
    Holdings,
}

impl Page {
    /// All pages, in the order of their buttons and of the keys 1 to 3.
    pub const ALL: [Page; 3] = [Page::Overview, Page::Breakdown, Page::Holdings];

    /// The text on the button.
    pub fn label(self) -> &'static str {
        match self {
            Page::Overview => "Overview",
            Page::Breakdown => "Breakdown",
            Page::Holdings => "Holdings",
        }
    }
}

/// The state of the tab. The symbols are shared with Stocks, and this tab lists
/// those that are funds.
pub struct Etfs {
    pub focus: Focus,
    /// Selection among the funds.
    pub list_state: ListState,
    /// The ID of the fund on the right.
    pub open: Option<String>,
    pub page: Page,
    /// Selected fact, which is then explained.
    pub facts_state: ListState,
    pub breakdown_state: ListState,
    pub holdings: Holdings,
}

impl Default for Etfs {
    /// Starts in the search box, with no fund open.
    fn default() -> Self {
        Self {
            focus: Focus::Search,
            list_state: ListState::default(),
            open: None,
            page: Page::Overview,
            facts_state: ListState::default(),
            breakdown_state: ListState::default(),
            holdings: Holdings::default(),
        }
    }
}

/// The positions in `Symbols::entries` of those that are funds.
pub fn listed_funds(symbols: &Symbols) -> Vec<usize> {
    let entries = symbols.entries.iter().enumerate();
    entries
        .filter(|(_, entry)| !entry.symbol.is_equity())
        .map(|(i, _)| i)
        .collect()
}

/// A single table of a fund, if it is in memory. It is lent and not copied, as
/// some funds hold thousands of bonds.
pub fn table<'a>(id: &str, kind: ReportKind, symbols: &'a Symbols) -> Option<&'a Table> {
    let loaded = symbols.reports.get(&(id.to_string(), kind))?;
    Some(loaded.report.table(Period::Annual))
}

/// Adds the selected holding of a fund or firm to Symbols, or removes it.
pub fn toggle_holding(
    holdings: &Holdings,
    (id, kind): (&str, ReportKind),
    symbols: &mut Symbols,
    shared: &mut Shared,
) {
    let Some(table) = table(id, kind, symbols) else {
        return;
    };
    let Some(row) = holdings.selected(table) else {
        return;
    };
    match symbol_in(table, row) {
        Some(symbol) => symbols.toggle(symbol, shared),
        None => {
            let name = &table.rows[row][0];
            shared.status = format!("Cannot add {name}: not a stock or fund with a known ticker");
        }
    }
}

impl Etfs {
    /// Goes to the list if the last session left some funds.
    pub fn restore(&mut self, symbols: &Symbols) {
        if !listed_funds(symbols).is_empty() {
            self.focus = Focus::List;
            self.list_state.select(Some(0));
        }
    }

    /// The position of the selected fund in `Symbols::entries`.
    fn selected(&self, symbols: &Symbols) -> Option<usize> {
        listed_funds(symbols)
            .get(self.list_state.selected()?)
            .copied()
    }

    /// Identifies the selected row, so its text can scroll.
    pub fn selected_id(&self, symbols: &Symbols) -> Option<String> {
        match self.focus {
            Focus::Search => None,
            Focus::Results => {
                let selected = symbols.results_state.selected()?;
                symbols.results.get(selected).map(|s| s.id.clone())
            }
            Focus::List => Some(symbols.entries[self.selected(symbols)?].symbol.id.clone()),
            Focus::Table => Some(format!(
                "{:?} {:?}",
                self.open,
                self.holdings.state.selected()
            )),
        }
    }

    /// The open fund's table with holdings.
    fn holdings_table<'a>(&self, symbols: &'a Symbols) -> Option<&'a Table> {
        table(self.open.as_deref()?, ReportKind::EtfHoldings, symbols)
    }

    /// The largest holdings of the open fund as a list, to save it.
    pub fn holdings_list(&self, symbols: &Symbols) -> Option<List> {
        let id = self.open.as_deref()?;
        let facts = funds::facts(id, symbols);
        let count = facts.iter().find(|f| f.field == "holdings_count");
        let source = count.map_or("", |fact| fact.source.as_str());
        let description = format!("The largest stocks of {id}. {source}, from the SEC");
        to_list(
            self.holdings_table(symbols)?,
            &format!("{id} holdings"),
            description,
        )
    }

    /// Whether the focus is on what is open on the right.
    pub fn is_showing(&self) -> bool {
        self.focus == Focus::Table && self.open.is_some()
    }

    /// Whether letters are text, and not commands.
    pub fn is_typing(&self) -> bool {
        self.focus == Focus::Search || self.holdings.typing
    }

    /// Handles a key: first text being typed, then the keys for all panels, and
    /// then those of the panel with the focus.
    pub fn on_key(&mut self, key: KeyEvent, symbols: &mut Symbols, shared: &mut Shared) {
        if self.focus == Focus::Search {
            match symbols.on_search_key(key, shared) {
                SearchKey::Submit => self.focus = Focus::Results,
                SearchKey::Next if symbols.results.is_empty() => self.focus = Focus::List,
                SearchKey::Next => self.focus = Focus::Results,
                SearchKey::Previous => self.focus = Focus::Table,
                SearchKey::Edited => {}
            }
            return;
        }
        if self.holdings.typing {
            return self.holdings.on_filter_key(key);
        }
        match key.code {
            KeyCode::Char('/') => self.focus = Focus::Search,
            KeyCode::Tab => self.focus = cycle(&ORDER, self.focus, 1),
            KeyCode::BackTab => self.focus = cycle(&ORDER, self.focus, -1),
            KeyCode::Char(c @ '1'..='3') => self.page = Page::ALL[c as usize - '1' as usize],
            KeyCode::Char('r') => match self.open.clone() {
                Some(id) => self.fetch(&id, Fetch::Again, symbols, shared),
                None => shared.status = "Open a fund first, then r gets it again".into(),
            },
            code => match self.focus {
                Focus::Results => self.on_results_key(code, symbols, shared),
                Focus::Table => self.on_table_key(code, symbols, shared),
                _ => self.on_list_key(code, symbols, shared),
            },
        }
    }

    /// Handles a key in the results. Only funds can be added here.
    fn on_results_key(&mut self, code: KeyCode, symbols: &mut Symbols, shared: &mut Shared) {
        let selected = symbols.results_state.selected();
        let symbol = selected.and_then(|i| symbols.results.get(i));
        if matches!(code, KeyCode::Enter | KeyCode::Char('w'))
            && let Some(symbol) = symbol.filter(|symbol| symbol.is_equity())
        {
            let id = &symbol.id;
            shared.status = format!("{id} is a company; the Fundamentals tab has its reports");
            return;
        }
        let adds = code == KeyCode::Char('w');
        let opened = symbols.on_results_key(code, shared);
        // `w` adds without opening, so select what it added.
        let index = opened.or_else(|| {
            let id = selected.and_then(|i| Some(&symbols.results.get(i)?.id))?;
            let added = symbols.entries.iter().position(|e| e.symbol.id == *id);
            added.filter(|_| adds)
        });
        let Some(index) = index else { return };
        let position = listed_funds(symbols).iter().position(|i| *i == index);
        self.list_state.select(position);
        if opened.is_some() {
            self.open_fund(index, symbols, shared);
        }
    }

    /// Handles a key in the list of funds.
    fn on_list_key(&mut self, code: KeyCode, symbols: &mut Symbols, shared: &mut Shared) {
        let count = listed_funds(symbols).len();
        let page = usize::from(shared.hits.list.height);
        if list_key(&mut self.list_state, count, page, code) {
            return;
        }
        let Some(index) = self.selected(symbols) else {
            return;
        };
        match code {
            KeyCode::Enter => self.open_fund(index, symbols, shared),
            KeyCode::Right | KeyCode::Char('l') if self.open.is_some() => self.focus = Focus::Table,
            KeyCode::Char('w') => symbols.toggle_saved(index, shared),
            KeyCode::Char('d') => {
                symbols.remove(index, shared);
                self.drop_removed(symbols);
            }
            _ => {}
        }
    }

    /// Handles a key on the right side.
    fn on_table_key(&mut self, code: KeyCode, symbols: &mut Symbols, shared: &mut Shared) {
        let page = usize::from(shared.hits.table.height);
        let Some(id) = self.open.clone() else {
            self.focus = Focus::List;
            return;
        };
        let used = match self.page {
            Page::Overview => {
                let count = funds::facts(&id, symbols).len();
                list_key(&mut self.facts_state, count, page, code)
            }
            Page::Breakdown => {
                let count =
                    table(&id, ReportKind::EtfBreakdown, symbols).map_or(0, |t| t.rows.len());
                list_key(&mut self.breakdown_state, count, page, code)
            }
            Page::Holdings if matches!(code, KeyCode::Enter | KeyCode::Char(' ')) => {
                let key = (id.as_str(), ReportKind::EtfHoldings);
                toggle_holding(&self.holdings, key, symbols, shared);
                self.drop_removed(symbols);
                // The open fund may have moved in the list.
                let mut funds = listed_funds(symbols).into_iter();
                let open = funds.position(|i| symbols.entries[i].symbol.id == id);
                self.list_state.select(open.or(self.list_state.selected()));
                true
            }
            Page::Holdings => {
                let table = self.holdings_table(symbols);
                self.holdings.on_key(code, table, page)
            }
        };
        if !used && matches!(code, KeyCode::Esc | KeyCode::Left | KeyCode::Char('h')) {
            self.focus = Focus::List;
        }
    }

    /// Shows a fund, from memory or from files that are new enough, or else
    /// gets it.
    fn open_fund(&mut self, index: usize, symbols: &mut Symbols, shared: &mut Shared) {
        let id = symbols.entries[index].symbol.id.clone();
        if self.open.as_ref() != Some(&id) {
            self.facts_state = ListState::default().with_selected(Some(0));
            self.breakdown_state = ListState::default().with_selected(Some(0));
            self.holdings.restart("");
            self.open = Some(id.clone());
        }
        self.focus = Focus::Table;
        shared.status.clear();
        self.fetch(&id, Fetch::Asked, symbols, shared);
    }

    /// Asks for all there is on a fund: the filings, and prices for the yield.
    fn fetch(&self, id: &str, fetch: Fetch, symbols: &mut Symbols, shared: &mut Shared) {
        let key: Key = (id.to_string(), ReportKind::EtfFacts);
        symbols.fetch_reports(&[key], fetch, shared);
    }

    /// The listed funds as a list without a name.
    pub fn as_list(&self, symbols: &Symbols) -> List {
        let funds = listed_funds(symbols).into_iter();
        let funds = funds.map(|i| symbols.entries[i].symbol.clone());
        List::unnamed(Content::Etfs(funds.collect()))
    }

    /// Shows these funds, instead of the ones there or added to them. The
    /// companies that Stocks has stay.
    pub fn load(&mut self, funds: Vec<Symbol>, add: bool, symbols: &mut Symbols) {
        symbols.load(funds, |symbol| !add && !symbol.is_equity());
        self.drop_removed(symbols);
        self.focus = Focus::List;
        if self.list_state.selected().is_none() {
            self.list_state.select(Some(0));
        }
    }

    /// Closes the open fund if it is no longer listed.
    pub fn drop_removed(&mut self, symbols: &Symbols) {
        clamp_selection(&mut self.list_state, listed_funds(symbols).len());
        let listed = |id: &String| symbols.entries.iter().any(|e| e.symbol.id == *id);
        if !self.open.as_ref().is_some_and(listed) {
            self.open = None;
            self.holdings.typing = false;
            if self.focus == Focus::Table {
                self.focus = Focus::List;
            }
        }
    }

    /// Finds out what was clicked, from where things were last drawn.
    pub fn on_click(&mut self, pos: Position, symbols: &mut Symbols, shared: &mut Shared) {
        self.holdings.typing = false;
        let hits = &shared.hits;
        if let Some((_, page)) = hits.pages.iter().find(|(rect, _)| rect.contains(pos)) {
            self.page = *page;
            self.focus = Focus::Table;
        } else if hits.search.contains(pos) {
            self.focus = Focus::Search;
        } else if hits.results.contains(pos) {
            self.focus = Focus::Results;
            let count = symbols.results.len();
            let state = &symbols.results_state;
            if let Some(i) = item_at(hits.results, pos, state, count, RESULT_HEIGHT) {
                symbols.results_state.select(Some(i));
                self.on_results_key(KeyCode::Enter, symbols, shared);
            }
        } else if hits.list.contains(pos) {
            self.focus = Focus::List;
            let count = listed_funds(symbols).len();
            if let Some(i) = item_at(hits.list, pos, &self.list_state, count, 1) {
                self.list_state.select(Some(i));
                self.on_list_key(KeyCode::Enter, symbols, shared);
            }
        } else if hits.table.contains(pos) && self.open.is_some() {
            self.focus = Focus::Table;
            let state = match self.page {
                Page::Overview => &mut self.facts_state,
                Page::Breakdown => &mut self.breakdown_state,
                Page::Holdings => &mut self.holdings.state,
            };
            // Drawing puts the selection back if there are fewer rows.
            if let Some(i) = item_at(hits.table, pos, state, usize::MAX, 1) {
                state.select(Some(i));
            }
        }
    }

    /// Scrolls the panel under the mouse.
    pub fn on_wheel(
        &mut self,
        pos: Position,
        delta: isize,
        symbols: &mut Symbols,
        shared: &Shared,
    ) {
        let hits = &shared.hits;
        if hits.results.contains(pos) {
            let count = symbols.results.len();
            move_selection(&mut symbols.results_state, count, delta);
        } else if hits.list.contains(pos) {
            move_selection(&mut self.list_state, listed_funds(symbols).len(), delta);
        } else if hits.table.contains(pos) {
            let state = match self.page {
                Page::Overview => &mut self.facts_state,
                Page::Breakdown => &mut self.breakdown_state,
                Page::Holdings => &mut self.holdings.state,
            };
            move_selection(state, usize::MAX, delta);
        }
    }
}
