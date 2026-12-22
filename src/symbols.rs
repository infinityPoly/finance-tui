//! Stock symbols: searching, and the list shared by Stocks and Fundamentals.

use std::sync::mpsc::Sender;

use ratatui::{
    crossterm::event::{KeyCode, KeyEvent},
    widgets::ListState,
};

use crate::{
    api::alpha_vantage::{Request, Symbol},
    app::Shared,
    nav::{SearchBox, SearchKey, move_selection},
    store::usage::Usage,
};

pub const NO_KEY: &str = "Add ALPHAVANTAGE_KEY=<your key> to .env and restart to use this tab";

pub struct Entry {
    pub symbol: Symbol,
    /// Saved entries are remembered between runs.
    pub saved: bool,
}

pub struct Symbols {
    pub search: SearchBox,
    pub results: Vec<Symbol>,
    pub results_state: ListState,
    pub entries: Vec<Entry>,
    pub usage: Usage,
    search_id: u64,
    requests: Option<Sender<Request>>,
}

impl Symbols {
    pub fn new(requests: Option<Sender<Request>>, usage: Usage) -> Self {
        Self {
            search: SearchBox::default(),
            results: Vec::new(),
            results_state: ListState::default(),
            entries: Vec::new(),
            usage,
            search_id: 0,
            requests,
        }
    }

    pub fn restore(&mut self, symbols: Vec<Symbol>) {
        self.entries = symbols
            .into_iter()
            .map(|symbol| Entry {
                symbol,
                saved: true,
            })
            .collect();
    }

    pub fn saved(&self) -> Vec<Symbol> {
        self.entries
            .iter()
            .filter(|e| e.saved)
            .map(|e| e.symbol.clone())
            .collect()
    }

    pub fn has_key(&self) -> bool {
        self.requests.is_some()
    }

    /// Sends a request and counts it. Returns whether it was sent.
    pub fn send(&mut self, request: Request, shared: &mut Shared) -> bool {
        let Some(requests) = &self.requests else {
            shared.status = NO_KEY.into();
            return false;
        };
        if requests.send(request).is_err() {
            shared.status = "The download thread has stopped; please restart".into();
            return false;
        }
        self.usage.add(shared.today);
        true
    }

    /// Handles a key typed in the search box. Returns the key if it means
    /// leaving the box.
    pub fn on_search_key(&mut self, key: KeyEvent, shared: &mut Shared) -> SearchKey {
        let result = self.search.on_key(key);
        if matches!(result, SearchKey::Submit) {
            let text = self.search.query.trim().to_string();
            if text.is_empty() {
                return SearchKey::Edited;
            }
            self.search_id += 1;
            if self.send(
                Request::Search {
                    id: self.search_id,
                    text: text.clone(),
                },
                shared,
            ) {
                shared.status = format!("Searching for \"{text}\"...");
            }
        }
        result
    }

    pub fn on_search(&mut self, id: u64, result: Result<Vec<Symbol>, String>, shared: &mut Shared) {
        if id != self.search_id {
            return; // replaced by a newer search
        }
        match result {
            Ok(results) => {
                shared.status = match results.len() {
                    0 => format!("No symbols found for \"{}\"", self.search.query),
                    n => format!("{n} results. Enter adds one to Symbols, w also saves it"),
                };
                self.results_state = ListState::default();
                if !results.is_empty() {
                    self.results_state.select(Some(0));
                }
                self.results = results;
            }
            Err(error) => shared.status = format!("Search failed: {error}"),
        }
    }

    /// Handles a key in the results list. Returns the index in `entries` of
    /// a symbol that was opened.
    pub fn on_results_key(&mut self, code: KeyCode, shared: &mut Shared) -> Option<usize> {
        match code {
            KeyCode::Up | KeyCode::Char('k') => {
                move_selection(&mut self.results_state, self.results.len(), -1)
            }
            KeyCode::Down | KeyCode::Char('j') => {
                move_selection(&mut self.results_state, self.results.len(), 1)
            }
            KeyCode::Enter => return self.open_result(),
            KeyCode::Char('w') => {
                let index = self.open_result()?;
                self.toggle_saved(index, shared);
            }
            _ => {}
        }
        None
    }

    /// Adds the selected result to the list, if it is not there yet.
    pub fn open_result(&mut self) -> Option<usize> {
        let symbol = self.results.get(self.results_state.selected()?)?;
        let existing = self.entries.iter().position(|e| e.symbol.id == symbol.id);
        Some(existing.unwrap_or_else(|| {
            self.entries.push(Entry {
                symbol: symbol.clone(),
                saved: false,
            });
            self.entries.len() - 1
        }))
    }

    pub fn toggle_saved(&mut self, index: usize, shared: &mut Shared) {
        if let Some(entry) = self.entries.get_mut(index) {
            entry.saved = !entry.saved;
            let verb = if entry.saved {
                "Saved"
            } else {
                "No longer saved:"
            };
            shared.status = format!("{verb} {}", entry.symbol.id);
        }
    }

    pub fn remove(&mut self, index: usize, shared: &mut Shared) -> Option<Symbol> {
        if index >= self.entries.len() {
            return None;
        }
        let removed = self.entries.remove(index).symbol;
        shared.status = format!("Removed {} from Symbols", removed.id);
        Some(removed)
    }
}
