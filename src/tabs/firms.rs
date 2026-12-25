//! The 13F tab: what investment firms hold. Finds firms by their own name, and
//! by what they hold.

// ratatui: keys, positions of the mouse, and `ListState` for selections.
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent},
    layout::Position,
    widgets::ListState,
};

use crate::{
    api::{Failure, Request, Source, Symbol},
    app::Shared,
    holdings::{Holdings, to_list},
    lists::{Content, List},
    nav::{Focus, SearchBox, SearchKey, clamp_selection, cycle, item_at, list_key, move_selection},
    report::{ReportKind, Table},
    reports::Fetch,
    symbols::{Entry, Symbols},
    tabs::etfs::{table, toggle_holding},
    ui::widgets::RESULT_HEIGHT,
};

/// The panels in the order that Tab goes through them.
const ORDER: [Focus; 4] = [Focus::Search, Focus::Results, Focus::List, Focus::Table];

/// The state of the tab. Its firms are apart from the symbols of other tabs,
/// but their reports are kept in the same place.
pub struct Firms {
    pub focus: Focus,
    pub search: SearchBox,
    pub results: Vec<Symbol>,
    pub results_state: ListState,
    /// The words that led to the results.
    pub searched: String,
    pub entries: Vec<Entry>,
    pub list_state: ListState,
    /// The ID of the firm on the right.
    pub open: Option<String>,
    pub holdings: Holdings,
    search_id: u64,
}

impl Default for Firms {
    /// Starts in the search box, without any firms.
    fn default() -> Self {
        Self {
            focus: Focus::Search,
            search: SearchBox::default(),
            results: Vec::new(),
            results_state: ListState::default(),
            searched: String::new(),
            entries: Vec::new(),
            list_state: ListState::default(),
            open: None,
            holdings: Holdings::default(),
            search_id: 0,
        }
    }
}

/// Whether a result was found because of what the firm holds.
pub fn is_holder(result: &Symbol) -> bool {
    result.kind == "Holder"
}

impl Firms {
    /// Lists the firms of the last session.
    pub fn restore(&mut self, firms: Vec<Symbol>) {
        if firms.is_empty() {
            return;
        }
        let entry = |symbol| Entry {
            symbol,
            saved: true,
        };
        self.entries = firms.into_iter().map(entry).collect();
        self.focus = Focus::List;
        self.list_state.select(Some(0));
    }

    /// The firms to remember for the next run.
    pub fn saved(&self) -> Vec<Symbol> {
        let saved = self.entries.iter().filter(|e| e.saved);
        saved.map(|e| e.symbol.clone()).collect()
    }

    /// Identifies the selected row, so its text can scroll.
    pub fn selected_id(&self) -> Option<String> {
        match self.focus {
            Focus::Search => None,
            Focus::Results => {
                let result = self.results.get(self.results_state.selected()?)?;
                Some(result.id.clone())
            }
            Focus::List => {
                let entry = self.entries.get(self.list_state.selected()?)?;
                Some(entry.symbol.id.clone())
            }
            Focus::Table => Some(format!(
                "{:?} {:?}",
                self.open,
                self.holdings.state.selected()
            )),
        }
    }

    /// The firm on the right.
    pub fn open_firm(&self) -> Option<&Symbol> {
        let open = self.open.as_ref()?;
        let entry = self.entries.iter().find(|e| e.symbol.id == *open)?;
        Some(&entry.symbol)
    }

    /// The holdings of that firm.
    pub fn table<'a>(&self, symbols: &'a Symbols) -> Option<&'a Table> {
        table(self.open.as_deref()?, ReportKind::FirmHoldings, symbols)
    }

    /// A total from the report of the open firm, such as `report_date`.
    pub fn fact<'a>(&self, field: &str, symbols: &'a Symbols) -> Option<&'a str> {
        let facts = table(self.open.as_deref()?, ReportKind::FirmFacts, symbols)?;
        let row = facts.rows.iter().find(|row| row[0] == field)?;
        Some(&row[1])
    }

    /// The largest holdings of the open firm as a list, to save it.
    pub fn holdings_list(&self, symbols: &Symbols) -> Option<List> {
        let name = &self.open_firm()?.name;
        let date = self.fact("report_date", symbols).unwrap_or_default();
        let description =
            format!("The largest US stocks and funds of {name} on {date}, from form 13F");
        to_list(self.table(symbols)?, name, description)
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
            match self.search.on_key(key) {
                SearchKey::Submit => self.start_search(symbols, shared),
                SearchKey::Next if self.results.is_empty() => self.focus = Focus::List,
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
            KeyCode::Char('r') => match self.open.clone() {
                Some(id) => fetch(id, Fetch::Again, symbols, shared),
                None => shared.status = "Open a firm first, then r gets it again".into(),
            },
            code => match self.focus {
                Focus::Results => self.on_results_key(code, symbols, shared),
                Focus::Table => self.on_table_key(code, symbols, shared),
                _ => self.on_list_key(code, symbols, shared),
            },
        }
    }

    /// Asks the SEC for firms.
    fn start_search(&mut self, symbols: &mut Symbols, shared: &mut Shared) {
        let text = self.search.query.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.search_id += 1;
        let id = self.search_id;
        let request = Request::Search {
            id,
            text: text.clone(),
        };
        if symbols.send(Source::Sec13f, request, shared) {
            shared.status = format!("Searching for firms named \"{text}\" or holding it...");
            self.searched = text;
            self.focus = Focus::Results;
        }
    }

    /// Shows the results of a search, or why it failed.
    pub fn on_search(
        &mut self,
        id: u64,
        result: Result<Vec<Symbol>, Failure>,
        shared: &mut Shared,
    ) {
        if id != self.search_id {
            return; // replaced by a newer search
        }
        match result {
            Ok(results) => {
                let holders = results.iter().filter(|r| is_holder(r)).count();
                let named = results.len() - holders;
                shared.status = if results.is_empty() {
                    format!("No 13F reports found for \"{}\"", self.searched)
                } else {
                    // The SEC gives one page of matches, in no useful order.
                    let more = if holders > 0 {
                        ", of maybe many more"
                    } else {
                        ""
                    };
                    format!("{named} firms by name, {holders} by what they hold{more}")
                };
                let first = (!results.is_empty()).then_some(0);
                self.results_state = ListState::default().with_selected(first);
                self.results = results;
            }
            Err(error) => shared.status = format!("Search failed: {}", error.message),
        }
    }

    /// Handles a key in the results.
    fn on_results_key(&mut self, code: KeyCode, symbols: &mut Symbols, shared: &mut Shared) {
        let selected = self.results_state.selected();
        let result = selected.and_then(|i| self.results.get(i)).cloned();
        match (code, result) {
            (KeyCode::Enter | KeyCode::Char('w'), Some(mut firm)) => {
                // For a firm found by a holding, show that holding.
                let filter = if is_holder(&firm) {
                    self.searched.clone()
                } else {
                    String::new()
                };
                firm.kind = "Firm".into();
                let known = self.entries.iter().position(|e| e.symbol.id == firm.id);
                let index = known.unwrap_or(self.entries.len());
                if known.is_none() {
                    self.entries.push(Entry {
                        symbol: firm,
                        saved: false,
                    });
                }
                self.list_state.select(Some(index));
                if code == KeyCode::Enter {
                    self.open_entry(index, &filter, symbols, shared);
                } else {
                    self.toggle_saved(index, shared);
                }
            }
            _ => {
                let page = usize::from(shared.hits.results.height / RESULT_HEIGHT);
                list_key(&mut self.results_state, self.results.len(), page, code);
            }
        }
    }

    /// Handles a key in the list of firms.
    fn on_list_key(&mut self, code: KeyCode, symbols: &mut Symbols, shared: &mut Shared) {
        let page = usize::from(shared.hits.list.height);
        if list_key(&mut self.list_state, self.entries.len(), page, code) {
            return;
        }
        let selected = self.list_state.selected();
        let Some(index) = selected.filter(|i| *i < self.entries.len()) else {
            return;
        };
        match code {
            KeyCode::Enter => self.open_entry(index, "", symbols, shared),
            KeyCode::Right | KeyCode::Char('l') if self.open.is_some() => self.focus = Focus::Table,
            KeyCode::Char('w') => self.toggle_saved(index, shared),
            KeyCode::Char('d') => {
                let removed = self.entries.remove(index).symbol;
                symbols.stop_reports(Some(&removed.id));
                shared.status = format!("Removed {}", removed.name);
                if self.open.as_ref() == Some(&removed.id) {
                    self.open = None;
                }
                clamp_selection(&mut self.list_state, self.entries.len());
            }
            _ => {}
        }
    }

    /// The listed firms as a list without a name.
    pub fn as_list(&self) -> List {
        let firms = self.entries.iter().map(|e| e.symbol.clone());
        List::unnamed(Content::Firms(firms.collect()))
    }

    /// Shows these firms, instead of the ones there or added to them. They are
    /// kept for the next run.
    pub fn load(&mut self, firms: Vec<Symbol>, add: bool, symbols: &mut Symbols) {
        if !add {
            for Entry { symbol, .. } in std::mem::take(&mut self.entries) {
                if firms.iter().all(|firm| firm.id != symbol.id) {
                    symbols.stop_reports(Some(&symbol.id));
                }
            }
        }
        for symbol in firms {
            match self.entries.iter_mut().find(|e| e.symbol.id == symbol.id) {
                Some(entry) => entry.saved = true,
                None => self.entries.push(Entry {
                    symbol,
                    saved: true,
                }),
            }
        }
        if self.open_firm().is_none() {
            self.open = None;
            self.holdings.typing = false;
        }
        self.focus = Focus::List;
        let selected = self.list_state.selected().unwrap_or(0);
        self.list_state.select(Some(selected));
        clamp_selection(&mut self.list_state, self.entries.len());
    }

    /// Keeps all firms for the next run.
    pub fn keep_all(&mut self) {
        for entry in &mut self.entries {
            entry.saved = true;
        }
    }

    /// Handles a key in the holdings.
    fn on_table_key(&mut self, code: KeyCode, symbols: &mut Symbols, shared: &mut Shared) {
        if let (KeyCode::Enter | KeyCode::Char(' '), Some(id)) = (code, &self.open) {
            let key = (id.as_str(), ReportKind::FirmHoldings);
            return toggle_holding(&self.holdings, key, symbols, shared);
        }
        let page = usize::from(shared.hits.table.height);
        let used = self.open.is_some() && self.holdings.on_key(code, self.table(symbols), page);
        if !used && matches!(code, KeyCode::Esc | KeyCode::Left | KeyCode::Char('h')) {
            self.focus = Focus::List;
        }
    }

    /// Keeps a firm for the next run, or stops doing so.
    fn toggle_saved(&mut self, index: usize, shared: &mut Shared) {
        let entry = &mut self.entries[index];
        entry.saved = !entry.saved;
        let verb = if entry.saved {
            "Saved"
        } else {
            "No longer saved:"
        };
        shared.status = format!("{verb} {}", entry.symbol.name);
    }

    /// Shows what a firm holds, from memory or from files that are new enough,
    /// or else gets it.
    fn open_entry(
        &mut self,
        index: usize,
        filter: &str,
        symbols: &mut Symbols,
        shared: &mut Shared,
    ) {
        let id = self.entries[index].symbol.id.clone();
        if self.open.as_ref() != Some(&id) || !filter.is_empty() {
            self.holdings.restart(filter);
        }
        self.open = Some(id.clone());
        self.focus = Focus::Table;
        shared.status.clear();
        fetch(id, Fetch::Asked, symbols, shared);
    }

    /// Finds out what was clicked, from where things were last drawn.
    pub fn on_click(&mut self, pos: Position, symbols: &mut Symbols, shared: &mut Shared) {
        self.holdings.typing = false;
        let hits = &shared.hits;
        if hits.search.contains(pos) {
            self.focus = Focus::Search;
        } else if hits.results.contains(pos) {
            self.focus = Focus::Results;
            let (state, count) = (&self.results_state, self.results.len());
            if let Some(i) = item_at(hits.results, pos, state, count, RESULT_HEIGHT) {
                self.results_state.select(Some(i));
                self.on_results_key(KeyCode::Enter, symbols, shared);
            }
        } else if hits.list.contains(pos) {
            self.focus = Focus::List;
            let count = self.entries.len();
            if let Some(i) = item_at(hits.list, pos, &self.list_state, count, 1) {
                self.list_state.select(Some(i));
                self.on_list_key(KeyCode::Enter, symbols, shared);
            }
        } else if hits.table.contains(pos) && self.open.is_some() {
            self.focus = Focus::Table;
            // Drawing puts the selection back if there are fewer rows.
            if let Some(i) = item_at(hits.table, pos, &self.holdings.state, usize::MAX, 1) {
                self.holdings.state.select(Some(i));
            }
        }
    }

    /// Scrolls the panel under the mouse.
    pub fn on_wheel(&mut self, pos: Position, delta: isize, shared: &Shared) {
        let hits = &shared.hits;
        if hits.results.contains(pos) {
            move_selection(&mut self.results_state, self.results.len(), delta);
        } else if hits.list.contains(pos) {
            move_selection(&mut self.list_state, self.entries.len(), delta);
        } else if hits.table.contains(pos) {
            move_selection(&mut self.holdings.state, usize::MAX, delta);
        }
    }
}

/// Asks for the 13F report of a firm.
fn fetch(id: String, fetch: Fetch, symbols: &mut Symbols, shared: &mut Shared) {
    symbols.fetch_reports(&[(id, ReportKind::FirmHoldings)], fetch, shared);
}
