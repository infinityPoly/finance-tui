//! The Fundamentals tab: expand a symbol to its reports, and read them.

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent},
    layout::Position,
    widgets::ListState,
};

use crate::{
    api::alpha_vantage::Request,
    app::Shared,
    nav::{Focus, SearchKey, clamp_selection, cycle, item_at, move_selection},
    report::{Period, Report, ReportKind, Table},
    store::reports::ReportStore,
    symbols::Symbols,
    ui::widgets::RESULT_HEIGHT,
};

const ORDER: [Focus; 4] = [Focus::Search, Focus::Results, Focus::List, Focus::Table];

/// A row in the list of symbols and their reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// Index in `Symbols::entries`.
    Symbol(usize),
    Report(usize, ReportKind),
}

pub struct Loaded {
    pub report: Report,
    /// The day it was downloaded.
    pub date: NaiveDate,
}

#[derive(Debug, Clone, PartialEq)]
enum Deletion {
    Symbol(String),
    All,
}

type Key = (String, ReportKind);

pub struct Fundamentals {
    pub focus: Focus,
    /// Selection in the list of symbols and reports.
    pub list_state: ListState,
    /// The report on the right.
    pub open: Option<Key>,
    pub period: Period,
    /// Selected field in the table.
    pub table_state: ListState,
    /// First period shown in the table. Drawing clamps it.
    pub first_period: usize,
    pub loaded: HashMap<Key, Loaded>,
    pub loading: HashSet<Key>,
    expanded: HashSet<String>,
    confirming: Option<Deletion>,
    store: ReportStore,
}

impl Fundamentals {
    pub fn new(store: ReportStore) -> Self {
        Self {
            focus: Focus::Search,
            list_state: ListState::default(),
            open: None,
            period: Period::Annual,
            table_state: ListState::default(),
            first_period: 0,
            loaded: HashMap::new(),
            loading: HashSet::new(),
            expanded: HashSet::new(),
            confirming: None,
            store,
        }
    }

    pub fn restore(&mut self, symbols: &Symbols) {
        if !symbols.entries.is_empty() {
            self.focus = Focus::List;
            self.list_state.select(Some(0));
        }
    }

    pub fn rows(&self, symbols: &Symbols) -> Vec<Row> {
        let mut rows = Vec::new();
        for (i, entry) in symbols.entries.iter().enumerate() {
            rows.push(Row::Symbol(i));
            if self.expanded.contains(&entry.symbol.id) {
                rows.extend(ReportKind::ALL.map(|kind| Row::Report(i, kind)));
            }
        }
        rows
    }

    pub fn is_expanded(&self, id: &str) -> bool {
        self.expanded.contains(id)
    }

    fn selected_row(&self, symbols: &Symbols) -> Option<Row> {
        self.rows(symbols).get(self.list_state.selected()?).copied()
    }

    /// The open report's table for the chosen period.
    pub fn table(&self) -> Option<&Table> {
        Some(
            self.loaded
                .get(self.open.as_ref()?)?
                .report
                .table(self.period),
        )
    }

    pub fn selected_id(&self, symbols: &Symbols) -> Option<String> {
        match self.focus {
            Focus::Search => None,
            Focus::Results => symbols
                .results
                .get(symbols.results_state.selected()?)
                .map(|s| s.id.clone()),
            Focus::List => self.selected_row(symbols).map(|row| match row {
                Row::Symbol(i) | Row::Report(i, _) => {
                    format!("{} {row:?}", symbols.entries[i].symbol.id)
                }
            }),
            Focus::Table => Some(format!("{:?} {:?}", self.open, self.table_state.selected())),
        }
    }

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
        match key.code {
            KeyCode::Char('/') => self.focus = Focus::Search,
            KeyCode::Tab => self.focus = cycle(&ORDER, self.focus, 1),
            KeyCode::BackTab => self.focus = cycle(&ORDER, self.focus, -1),
            KeyCode::Char('a') => self.toggle_period(shared),
            KeyCode::Char('X') => self.ask(Deletion::All, shared),
            code => match self.focus {
                Focus::Results => {
                    if let Some(index) = symbols.on_results_key(code, shared) {
                        self.open_symbol(index, symbols, shared);
                    }
                }
                Focus::Table => self.on_table_key(code),
                _ => self.on_list_key(code, symbols, shared),
            },
        }
    }

    fn on_table_key(&mut self, code: KeyCode) {
        let fields = self.table().map_or(0, |t| t.fields().len());
        match code {
            KeyCode::Up | KeyCode::Char('k') => move_selection(&mut self.table_state, fields, -1),
            KeyCode::Down | KeyCode::Char('j') => move_selection(&mut self.table_state, fields, 1),
            KeyCode::Left | KeyCode::Char('h') => {
                self.first_period = self.first_period.saturating_sub(1)
            }
            KeyCode::Right | KeyCode::Char('l') => self.first_period += 1,
            KeyCode::Esc => self.focus = Focus::List,
            _ => {}
        }
    }

    fn on_list_key(&mut self, code: KeyCode, symbols: &mut Symbols, shared: &mut Shared) {
        let count = self.rows(symbols).len();
        match code {
            KeyCode::Up | KeyCode::Char('k') => {
                return move_selection(&mut self.list_state, count, -1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                return move_selection(&mut self.list_state, count, 1);
            }
            _ => {}
        }
        let Some(row) = self.selected_row(symbols) else {
            return;
        };
        let (Row::Symbol(index) | Row::Report(index, _)) = row;
        match (code, row) {
            (KeyCode::Enter, Row::Symbol(_)) => self.toggle_expanded(index, symbols, shared),
            (KeyCode::Enter, Row::Report(_, kind)) => {
                let id = symbols.entries[index].symbol.id.clone();
                self.open_report((id, kind), symbols, shared);
            }
            (KeyCode::Char('w'), _) => symbols.toggle_saved(index, shared),
            (KeyCode::Char('x'), _) => {
                self.ask(
                    Deletion::Symbol(symbols.entries[index].symbol.id.clone()),
                    shared,
                );
            }
            (KeyCode::Char('d'), _) => {
                if let Some(removed) = symbols.remove(index, shared) {
                    self.expanded.remove(&removed.id);
                    self.close(|id| id == removed.id);
                }
                let count = self.rows(symbols).len();
                clamp_selection(&mut self.list_state, count);
            }
            _ => {}
        }
    }

    /// Selects a symbol opened from the search results, and expands it.
    fn open_symbol(&mut self, index: usize, symbols: &Symbols, shared: &mut Shared) {
        self.focus = Focus::List;
        if !self.expanded.contains(&symbols.entries[index].symbol.id) {
            self.toggle_expanded(index, symbols, shared);
        }
        self.list_state.select(
            self.rows(symbols)
                .iter()
                .position(|row| *row == Row::Symbol(index)),
        );
    }

    fn toggle_expanded(&mut self, index: usize, symbols: &Symbols, shared: &mut Shared) {
        let symbol = &symbols.entries[index].symbol;
        if !symbol.is_equity() {
            shared.status = format!(
                "{} is not a company stock ({}), so it has no reports",
                symbol.id, symbol.kind
            );
        } else if !self.expanded.remove(&symbol.id) {
            self.expanded.insert(symbol.id.clone());
            shared.status = "Enter on a report loads it".into();
        }
    }

    /// Shows a report from memory or from today's files, or else fetches it.
    fn open_report(&mut self, key: Key, symbols: &mut Symbols, shared: &mut Shared) {
        self.focus = Focus::Table;
        if self.open.as_ref() != Some(&key) {
            self.open = Some(key.clone());
            self.table_state = ListState::default().with_selected(Some(0));
            self.first_period = 0;
        }
        shared.status.clear();
        if self.loading.contains(&key)
            || self
                .loaded
                .get(&key)
                .is_some_and(|l| l.date == shared.today)
        {
            return;
        }
        // An unreadable file counts as missing, so that it gets replaced.
        if let Ok(Some((report, date))) = self.store.load(&key.0, key.1) {
            // An older copy is still worth showing while the new one loads.
            self.loaded.insert(key.clone(), Loaded { report, date });
            if date == shared.today {
                shared.status = "Read from today's CSV files, no request needed".into();
                return;
            }
        }
        if symbols.send(
            Request::Report {
                symbol: key.0.clone(),
                kind: key.1,
            },
            shared,
        ) {
            shared.status = format!("Loading {} for {}...", key.1.label().to_lowercase(), key.0);
            self.loading.insert(key);
        }
    }

    pub fn on_report(
        &mut self,
        symbol: String,
        kind: ReportKind,
        result: Result<Report, String>,
        shared: &mut Shared,
    ) {
        let key = (symbol, kind);
        if !self.loading.remove(&key) {
            return; // the symbol was removed or its cache deleted meanwhile
        }
        match result {
            Ok(report) => {
                shared.status = match self.store.save(&key.0, kind, &report) {
                    Ok(dir) => format!(
                        "Saved {} {} to {}",
                        key.0,
                        kind.label().to_lowercase(),
                        dir.display()
                    ),
                    Err(error) => format!("Loaded, but could not save the CSV files: {error:#}"),
                };
                self.loaded.insert(
                    key,
                    Loaded {
                        report,
                        date: shared.today,
                    },
                );
            }
            Err(error) => {
                shared.status = match self.loaded.get(&key) {
                    Some(old) => format!("Showing the copy from {}. {error}", old.date),
                    None => format!("{}: {error}", key.0),
                };
            }
        }
    }

    fn toggle_period(&mut self, shared: &mut Shared) {
        if let Some((_, kind)) = &self.open
            && !kind.has_quarterly()
        {
            shared.status = format!("{} is a single table", kind.label());
            return;
        }
        // The two tables can have different fields, so keep the same one selected.
        let field = self.selected_field().map(|(name, _)| name);
        self.period = match self.period {
            Period::Annual => Period::Quarterly,
            Period::Quarterly => Period::Annual,
        };
        self.first_period = 0;
        let index = self.table().and_then(|t| {
            t.fields()
                .iter()
                .position(|&c| Some(&t.columns[c]) == field.as_ref())
        });
        self.table_state.select(Some(index.unwrap_or(0)));
    }

    /// Name and column of the field selected in the table.
    pub fn selected_field(&self) -> Option<(String, usize)> {
        let table = self.table()?;
        let column = *table.fields().get(self.table_state.selected()?)?;
        Some((table.columns[column].clone(), column))
    }

    fn ask(&mut self, deletion: Deletion, shared: &mut Shared) {
        shared.status = match &deletion {
            Deletion::Symbol(id) => {
                format!("Delete the saved CSV reports for {id}? y = yes, any other key = no")
            }
            Deletion::All => {
                "Delete the saved CSV reports for ALL symbols? y = yes, any other key = no".into()
            }
        };
        self.confirming = Some(deletion);
    }

    pub fn is_confirming(&self) -> bool {
        self.confirming.is_some()
    }

    pub fn on_confirm_key(&mut self, code: KeyCode, shared: &mut Shared) {
        let Some(deletion) = self.confirming.take() else {
            return;
        };
        if code != KeyCode::Char('y') {
            shared.status = "Nothing deleted".into();
            return;
        }
        let result = match &deletion {
            Deletion::Symbol(id) => self.store.delete(id),
            Deletion::All => self.store.delete_all(),
        };
        self.close(|id| deletion == Deletion::All || deletion == Deletion::Symbol(id.to_string()));
        shared.status = match result {
            Ok(count) => format!("Deleted {count} CSV files"),
            Err(error) => format!("Could not delete the CSV files: {error:#}"),
        };
    }

    /// Forgets reports in memory for the symbols that `matches` picks.
    fn close(&mut self, matches: impl Fn(&str) -> bool) {
        self.loaded.retain(|(id, _), _| !matches(id));
        self.loading.retain(|(id, _)| !matches(id));
        if self.open.as_ref().is_some_and(|(id, _)| matches(id)) {
            self.open = None;
            if self.focus == Focus::Table {
                self.focus = Focus::List;
            }
        }
    }

    pub fn on_click(&mut self, pos: Position, symbols: &mut Symbols, shared: &mut Shared) {
        let hits = &shared.hits;
        if hits.search.contains(pos) {
            self.focus = Focus::Search;
        } else if hits.results.contains(pos) {
            self.focus = Focus::Results;
            let clicked = item_at(
                hits.results,
                pos,
                &symbols.results_state,
                symbols.results.len(),
                RESULT_HEIGHT,
            );
            if clicked.is_some() {
                symbols.results_state.select(clicked);
                if let Some(index) = symbols.open_result() {
                    self.open_symbol(index, symbols, shared);
                }
            }
        } else if hits.list.contains(pos) {
            self.focus = Focus::List;
            let clicked = item_at(
                hits.list,
                pos,
                &self.list_state,
                self.rows(symbols).len(),
                1,
            );
            if clicked.is_some() {
                self.list_state.select(clicked);
                self.on_list_key(KeyCode::Enter, symbols, shared);
            }
        } else if hits.table.contains(pos) {
            self.focus = Focus::Table;
            let fields = self.table().map_or(0, |t| t.fields().len());
            if let Some(index) = item_at(hits.table, pos, &self.table_state, fields, 1) {
                self.table_state.select(Some(index));
            }
        }
    }

    pub fn on_wheel(
        &mut self,
        pos: Position,
        delta: isize,
        symbols: &mut Symbols,
        shared: &mut Shared,
    ) {
        if shared.hits.results.contains(pos) {
            move_selection(&mut symbols.results_state, symbols.results.len(), delta);
        } else if shared.hits.list.contains(pos) {
            let count = self.rows(symbols).len();
            move_selection(&mut self.list_state, count, delta);
        } else if shared.hits.table.contains(pos) {
            let fields = self.table().map_or(0, |t| t.fields().len());
            move_selection(&mut self.table_state, fields, delta);
        }
    }

    /// Catches up with symbols removed in the Stocks tab.
    pub fn drop_removed(&mut self, symbols: &Symbols) {
        let listed: HashSet<&str> = symbols
            .entries
            .iter()
            .map(|e| e.symbol.id.as_str())
            .collect();
        self.expanded.retain(|id| listed.contains(id.as_str()));
        self.close(|id| !listed.contains(id));
        let count = self.rows(symbols).len();
        clamp_selection(&mut self.list_state, count);
    }
}
