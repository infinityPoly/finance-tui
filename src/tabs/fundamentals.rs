//! The Fundamentals tab: read a company's reports, or compare companies.

use std::collections::HashSet;

// ratatui: keys, a position on the screen, and the selection of a list.
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent},
    layout::Position,
    widgets::ListState,
};

use super::inputs::InputForm;
use crate::{
    api::fred::SeriesMeta,
    app::Shared,
    assumptions::Input,
    nav::{Focus, SearchKey, clamp_selection, cycle, item_at, list_key, move_selection},
    plot::{Data, Plot},
    report::{Period, ReportKind, Table},
    reports::{Fetch, Key},
    series::Scaling,
    symbols::Symbols,
    ui::{format::humanize, widgets::RESULT_HEIGHT},
};

/// The panels in the order that Tab goes through them.
const ORDER: [Focus; 4] = [Focus::Search, Focus::Results, Focus::List, Focus::Table];

/// A row in the list of symbols and their reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// Index in `Symbols::entries`.
    Symbol(usize),
    Report(usize, ReportKind),
}

/// Which files to delete, once the user has confirmed it.
#[derive(Debug, Clone, PartialEq)]
enum Deletion {
    Symbol(String),
    All,
}

/// The state of the tab. The symbols and reports are not in it, as Stocks uses
/// them too.
pub struct Fundamentals {
    pub focus: Focus,
    /// Selection in the list of symbols and reports.
    pub list_state: ListState,
    /// The report on the right. When comparing, only its kind matters.
    pub open: Option<Key>,
    pub period: Period,
    /// Selected field in the table.
    pub table_state: ListState,
    /// First column shown in the table. Drawing clamps it.
    pub first_column: usize,
    /// Whether the right side compares stocks.
    pub comparing: bool,
    /// The stocks to compare, in the order they were picked.
    pub compared: Vec<String>,
    /// The selected field of each compared stock.
    pub plot: Plot,
    /// The scaling of the kind not shown: ratios are comparable as they are,
    /// but amounts need normalizing.
    other_scaling: Scaling,
    plot_has_ratios: bool,
    /// Scroll position of the explained terms, while they are shown.
    pub help: Option<ListState>,
    /// The open form for the inputs of a valuation.
    pub form: Option<InputForm>,
    /// Whether fair values at other rates take the place of the chart.
    pub shows_values: bool,
    expanded: HashSet<String>,
    confirming: Option<Deletion>,
}

impl Default for Fundamentals {
    /// Starts in the search box, with annual figures and no report open.
    fn default() -> Self {
        Self {
            focus: Focus::Search,
            list_state: ListState::default(),
            open: None,
            period: Period::Annual,
            table_state: ListState::default(),
            first_column: 0,
            comparing: false,
            compared: Vec::new(),
            plot: Plot {
                scaling: Scaling::Indexed,
                ..Plot::default()
            },
            other_scaling: Scaling::Raw,
            plot_has_ratios: false,
            help: None,
            form: None,
            shows_values: false,
            expanded: HashSet::new(),
            confirming: None,
        }
    }
}

impl Fundamentals {
    /// Brings back the stocks picked in the last session.
    pub fn restore(&mut self, compared: Vec<String>, symbols: &Symbols) {
        self.compared = compared;
        if !symbols.entries.is_empty() {
            self.focus = Focus::List;
            self.list_state.select(Some(0));
        }
    }

    /// The picked stocks to remember. Unsaved symbols are gone in the next run.
    pub fn compared_and_saved(&self, symbols: &Symbols) -> Vec<String> {
        let saved = |id: &&String| {
            symbols
                .entries
                .iter()
                .any(|e| e.saved && e.symbol.id == **id)
        };
        self.compared.iter().filter(saved).cloned().collect()
    }

    /// The rows of the list as it is now: each symbol, and its reports if
    /// expanded.
    pub fn rows(&self, symbols: &Symbols) -> Vec<Row> {
        let mut rows = Vec::new();
        for (i, entry) in symbols.entries.iter().enumerate() {
            rows.push(Row::Symbol(i));
            if self.expanded.contains(&entry.symbol.id) {
                rows.extend(ReportKind::LISTED.map(|kind| Row::Report(i, kind)));
            }
        }
        rows
    }

    /// Whether the reports of a symbol are listed below it.
    pub fn is_expanded(&self, id: &str) -> bool {
        self.expanded.contains(id)
    }

    /// The symbol or report that the selection is on.
    fn selected_row(&self, symbols: &Symbols) -> Option<Row> {
        self.rows(symbols).get(self.list_state.selected()?).copied()
    }

    /// The open report's table for the chosen period.
    pub fn table(&self, symbols: &Symbols) -> Option<Table> {
        symbols.reports.table(self.open.as_ref()?, self.period)
    }

    /// The tables being compared, by symbol. `None` for those not loaded.
    pub fn compared_tables(&self, symbols: &Symbols) -> Vec<(String, Option<Table>)> {
        let Some((_, kind)) = &self.open else {
            return Vec::new();
        };
        let table = |id: &String| symbols.reports.table(&(id.clone(), *kind), self.period);
        self.compared
            .iter()
            .map(|id| (id.clone(), table(id)))
            .collect()
    }

    /// API names of the fields listed in the table.
    pub fn fields(&self, symbols: &Symbols) -> Vec<String> {
        let tables: Vec<Table> = if self.comparing {
            self.compared_tables(symbols)
                .into_iter()
                .filter_map(|(_, table)| table)
                .collect()
        } else {
            self.table(symbols).into_iter().collect()
        };
        let mut fields = Vec::new();
        for table in &tables {
            for column in table.fields() {
                if !fields.contains(&table.columns[column]) {
                    fields.push(table.columns[column].clone());
                }
            }
        }
        fields
    }

    /// The API name of the selected field, which the chart shows.
    pub fn selected_field(&self, symbols: &Symbols) -> Option<String> {
        self.fields(symbols)
            .into_iter()
            .nth(self.table_state.selected()?)
    }

    /// Brings the comparison's plot in line with the stocks, report and field.
    pub fn update_comparison(&mut self, symbols: &Symbols) {
        let Some((_, kind)) = self.open.clone().filter(|_| self.comparing) else {
            return;
        };
        if self.plot_has_ratios != kind.is_calculated() {
            self.plot_has_ratios = !self.plot_has_ratios;
            std::mem::swap(&mut self.plot.scaling, &mut self.other_scaling);
        }
        let field = self.selected_field(symbols);
        self.plot
            .series
            .retain(|p| self.compared.contains(&p.meta.id));
        for (id, table) in self.compared_tables(symbols) {
            if self.plot.get(&id).is_none() {
                let entry = symbols.entries.iter().find(|e| e.symbol.id == id);
                let meta = SeriesMeta {
                    id: id.clone(),
                    title: entry.map(|e| e.symbol.name.clone()).unwrap_or_default(),
                    units: String::new(),
                    units_short: String::new(),
                    frequency_short: String::new(),
                };
                self.plot.add(meta, true, Data::Idle);
            }
            let Some(p) = self.plot.get_mut(&id) else {
                continue;
            };
            p.data = match (&table, &field) {
                (Some(table), Some(field)) => {
                    let currency = table
                        .currency()
                        .map(|c| format!(", {c}"))
                        .unwrap_or_default();
                    p.meta.units = humanize(field) + &currency;
                    let column = table.columns.iter().position(|c| c == field);
                    Data::Ready(column.map(|c| table.points(c)).unwrap_or_default())
                }
                _ if symbols.reports.is_loading(&(id, kind)) => Data::Loading,
                _ => Data::Failed,
            };
        }
    }

    /// Starts or ends the comparison of the picked stocks.
    fn toggle_comparing(&mut self, symbols: &mut Symbols, shared: &mut Shared) {
        if self.comparing {
            self.comparing = false;
            shared.status.clear();
            // Whatever was open may have changed kind and not be loaded.
            if let Some(key) = self.open.clone() {
                symbols.fetch_reports(&[key], Fetch::Automatic, shared);
            }
            return;
        }
        if self.compared.is_empty() {
            shared.status =
                "Pick stocks to compare first: press Space on each in the symbols list".into();
            return;
        }
        self.comparing = true;
        if self.open.is_none() {
            self.open = Some((self.compared[0].clone(), ReportKind::Ratios));
            self.table_state.select(Some(0));
        }
        self.first_column = 0;
        shared.status.clear();
        self.fetch_compared(symbols, Fetch::Asked, shared);
    }

    /// Gets the open kind of report for all stocks in the comparison.
    fn fetch_compared(&mut self, symbols: &mut Symbols, fetch: Fetch, shared: &mut Shared) {
        if let Some((_, kind)) = self.open {
            let keys: Vec<Key> = self.compared.iter().map(|id| (id.clone(), kind)).collect();
            symbols.fetch_reports(&keys, fetch, shared);
        }
    }

    /// Adds a stock to the comparison, or takes it out.
    fn toggle_compared(&mut self, index: usize, symbols: &mut Symbols, shared: &mut Shared) {
        let symbol = &symbols.entries[index].symbol;
        let id = symbol.id.clone();
        if !symbol.is_equity() {
            shared.status = format!(
                "{id} is not a company stock ({}), so it cannot be compared",
                symbol.kind
            );
        } else if let Some(at) = self.compared.iter().position(|other| *other == id) {
            self.compared.remove(at);
            shared.status = format!("{id} left the comparison");
            self.comparing &= !self.compared.is_empty();
        } else {
            self.compared.push(id.clone());
            if self.comparing {
                shared.status = format!("{id} joined the comparison");
                self.fetch_compared(symbols, Fetch::Automatic, shared);
            } else {
                shared.status = format!(
                    "{} picked. Press c to compare them",
                    self.compared.join(", ")
                );
            }
        }
    }

    /// Identifies the selected row, so its text can scroll.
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

    /// Handles a key: first the search box, then the plot's keys while
    /// comparing, then those of the tab, and last those of the panel with the
    /// focus.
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
        if self.comparing && self.help.is_none() && self.plot.on_key(key.code, shared) {
            return;
        }
        match key.code {
            KeyCode::Char('?') => self.toggle_help(shared),
            KeyCode::Esc if self.help.is_some() => self.help = None,
            KeyCode::Char('/') => self.focus = Focus::Search,
            KeyCode::Tab => self.focus = cycle(&ORDER, self.focus, 1),
            KeyCode::BackTab => self.focus = cycle(&ORDER, self.focus, -1),
            KeyCode::Char('a') => self.toggle_period(symbols, shared),
            KeyCode::Char('c') => self.toggle_comparing(symbols, shared),
            KeyCode::Char('r') => self.reload(symbols, shared),
            KeyCode::Char('X') => self.ask(Deletion::All, shared),
            KeyCode::Char('t') => self.open_form(Some(Input::Return), shared),
            KeyCode::Char('g') => self.open_form(Some(Input::Growth), shared),
            KeyCode::Char('i') => self.open_form(None, shared),
            KeyCode::Char('v') if self.is_valuing() => {
                self.shows_values = !self.shows_values;
                self.help = None;
            }
            code => match self.focus {
                Focus::Results => {
                    if let Some(index) = symbols.on_results_key(code, shared) {
                        self.open_symbol(index, symbols, shared);
                    }
                }
                Focus::Table => self.on_table_key(code, symbols),
                _ => self.on_list_key(code, symbols, shared),
            },
        }
    }

    /// Handles a key in the table: up and down for fields, left and right for
    /// periods.
    fn on_table_key(&mut self, code: KeyCode, symbols: &Symbols) {
        let fields = self.fields(symbols).len();
        match code {
            KeyCode::Up | KeyCode::Char('k') => move_selection(&mut self.table_state, fields, -1),
            KeyCode::Down | KeyCode::Char('j') => move_selection(&mut self.table_state, fields, 1),
            KeyCode::Left | KeyCode::Char('h') => {
                self.first_column = self.first_column.saturating_sub(1)
            }
            KeyCode::Right | KeyCode::Char('l') => self.first_column += 1,
            KeyCode::Esc => self.focus = Focus::List,
            _ => {}
        }
    }

    /// Handles a key in the list. It matches on the key and the row together,
    /// as some keys do different things on a symbol and on a report.
    fn on_list_key(&mut self, code: KeyCode, symbols: &mut Symbols, shared: &mut Shared) {
        let count = self.rows(symbols).len();
        let page = usize::from(shared.hits.list.height);
        if list_key(&mut self.list_state, count, page, code) {
            return;
        }
        let Some(row) = self.selected_row(symbols) else {
            return;
        };
        let (Row::Symbol(index) | Row::Report(index, _)) = row;
        match (code, row) {
            (KeyCode::Right | KeyCode::Char('l'), Row::Symbol(_)) => {
                if !self.is_expanded(&symbols.entries[index].symbol.id) {
                    self.toggle_expanded(index, symbols, shared);
                }
            }
            (KeyCode::Left | KeyCode::Char('h'), _) => {
                // From a report too, which then goes back to its symbol.
                if self.expanded.remove(&symbols.entries[index].symbol.id) {
                    self.select_symbol(index, symbols);
                }
            }
            (KeyCode::Char('+' | '='), _) => {
                let companies = symbols.entries.iter().filter(|e| e.symbol.is_equity());
                self.expanded = companies.map(|e| e.symbol.id.clone()).collect();
                if self.expanded.is_empty() {
                    shared.status = "Only company stocks have reports to show".into();
                }
                let selected = self.rows(symbols).iter().position(|r| *r == row);
                self.list_state.select(selected);
            }
            (KeyCode::Char('-'), _) => {
                self.expanded.clear();
                self.select_symbol(index, symbols);
            }
            (KeyCode::Enter, Row::Symbol(_)) => self.toggle_expanded(index, symbols, shared),
            (KeyCode::Enter, Row::Report(_, kind)) => {
                let id = symbols.entries[index].symbol.id.clone();
                self.open_report((id, kind), symbols, shared);
            }
            (KeyCode::Char(' '), _) => self.toggle_compared(index, symbols, shared),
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
                    self.compared.retain(|id| *id != removed.id);
                    self.comparing &= !self.compared.is_empty();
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
        self.select_symbol(index, symbols);
        if self.is_expanded(&symbols.entries[index].symbol.id) {
            self.reveal_reports(symbols, shared);
        } else {
            self.toggle_expanded(index, symbols, shared);
        }
    }

    /// Selects the row of a symbol. Rows move when others are expanded or
    /// collapsed.
    fn select_symbol(&mut self, index: usize, symbols: &Symbols) {
        let rows = self.rows(symbols);
        let position = rows.iter().position(|row| *row == Row::Symbol(index));
        self.list_state.select(position);
    }

    /// Scrolls down until the reports of the selected symbol are in view, or
    /// as many as fit below it.
    fn reveal_reports(&mut self, symbols: &Symbols, shared: &Shared) {
        let height = usize::from(shared.hits.list.height);
        let Some(row) = self.list_state.selected().filter(|_| height > 0) else {
            return;
        };
        if let Some(Row::Symbol(index)) = self.selected_row(symbols)
            && self.is_expanded(&symbols.entries[index].symbol.id)
        {
            let end = row + 1 + ReportKind::LISTED.len();
            let offset = self.list_state.offset_mut();
            *offset = (*offset).max(end.saturating_sub(height)).min(row);
        }
    }

    /// Shows or hides the reports below a symbol.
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
            self.reveal_reports(symbols, shared);
        }
    }

    /// Shows a report from memory or from today's files, or else fetches it.
    fn open_report(&mut self, key: Key, symbols: &mut Symbols, shared: &mut Shared) {
        self.focus = Focus::Table;
        let same_kind = self.open.as_ref().is_some_and(|open| open.1 == key.1);
        if self.open.as_ref() != Some(&key) {
            self.open = Some(key.clone());
            self.first_column = 0;
            if !same_kind {
                self.table_state = ListState::default().with_selected(Some(0));
            }
        }
        shared.status.clear();
        if self.comparing {
            self.fetch_compared(symbols, Fetch::Asked, shared);
        } else {
            symbols.fetch_reports(&[key], Fetch::Asked, shared);
        }
    }

    /// Whether the right side is about the value of companies.
    pub fn is_valuing(&self) -> bool {
        let open = self.open.as_ref();
        open.is_some_and(|(_, kind)| *kind == ReportKind::Dcf)
    }

    /// Opens the form for the inputs of the valuation on the right.
    fn open_form(&mut self, input: Option<Input>, shared: &mut Shared) {
        let open = self.open.as_ref().filter(|_| self.is_valuing());
        let Some((id, _)) = open else {
            shared.status = "Open a DCF valuation first, then t, g and i change its inputs".into();
            return;
        };
        let symbols = if self.comparing {
            self.compared.clone()
        } else {
            vec![id.clone()]
        };
        if self.comparing && input == Some(Input::Growth) {
            shared.status = "Each stock has its own growth: press c, then g in its report".into();
            return;
        }
        shared.status.clear();
        self.form = Some(InputForm::new(symbols, self.comparing, input));
    }

    /// Whether the next key belongs to a question or to the form.
    pub fn is_asking(&self) -> bool {
        self.confirming.is_some() || self.form.is_some()
    }

    /// Handles a key for the open question or form.
    pub fn on_answer(&mut self, key: KeyEvent, symbols: &mut Symbols, shared: &mut Shared) {
        let Some(form) = &mut self.form else {
            return self.on_confirm_key(key.code, symbols, shared);
        };
        if !form.on_key(key, &mut symbols.reports) {
            self.form = None;
        }
    }

    /// Shows or hides what the terms of the open report mean.
    fn toggle_help(&mut self, shared: &mut Shared) {
        if self.help.take().is_some() {
            return;
        }
        if self.open.is_none() {
            shared.status = "Open a report first, then ? explains its terms".into();
            return;
        }
        self.help = Some(ListState::default());
        self.focus = Focus::Table; // so that the arrow keys move through them
    }

    /// Gets new data for what is on the right.
    fn reload(&mut self, symbols: &mut Symbols, shared: &mut Shared) {
        if self.comparing {
            self.fetch_compared(symbols, Fetch::Again, shared);
        } else if let Some(key) = self.open.clone() {
            symbols.fetch_reports(&[key], Fetch::Again, shared);
        } else {
            shared.status = "Open a report first, then r gets it again".into();
        }
    }

    /// Switches between years and quarters.
    fn toggle_period(&mut self, symbols: &Symbols, shared: &mut Shared) {
        if let Some((_, kind)) = &self.open
            && !kind.has_quarterly()
        {
            shared.status = format!("{} is a single table", kind.label());
            return;
        }
        // The two tables can have different fields, so keep the same one selected.
        let field = self.selected_field(symbols);
        self.period = match self.period {
            Period::Annual => Period::Quarterly,
            Period::Quarterly => Period::Annual,
        };
        self.first_column = 0;
        let index = self
            .fields(symbols)
            .iter()
            .position(|f| Some(f) == field.as_ref());
        self.table_state.select(Some(index.unwrap_or(0)));
    }

    /// Asks before deleting files. The next key goes to `on_confirm_key`.
    fn ask(&mut self, deletion: Deletion, shared: &mut Shared) {
        shared.status = match &deletion {
            Deletion::Symbol(id) => {
                format!("Delete the saved CSV reports and prices for {id}? y = yes, any other key = no")
            }
            Deletion::All => {
                "Delete the saved CSV reports and prices for ALL symbols and firms? y = yes, any other key = no".into()
            }
        };
        self.confirming = Some(deletion);
    }

    /// Deletes the files if the key was `y`, and does nothing for any other.
    fn on_confirm_key(&mut self, code: KeyCode, symbols: &mut Symbols, shared: &mut Shared) {
        let Some(deletion) = self.confirming.take() else {
            return;
        };
        if code != KeyCode::Char('y') {
            shared.status = "Nothing deleted".into();
            return;
        }
        let symbol = match &deletion {
            Deletion::Symbol(id) => Some(id.as_str()),
            Deletion::All => None,
        };
        symbols.stop_reports(symbol);
        let result = symbols.reports.delete(symbol);
        self.close(|id| deletion == Deletion::All || deletion == Deletion::Symbol(id.to_string()));
        shared.status = match result {
            Ok(count) => format!("Deleted {count} CSV files"),
            Err(error) => format!("Could not delete the CSV files: {error:#}"),
        };
    }

    /// Closes the open report if `matches` picks its symbol. A comparison goes
    /// on with the stocks that are left.
    fn close(&mut self, matches: impl Fn(&str) -> bool) {
        if let Some((id, _)) = self.open.as_mut().filter(|(id, _)| matches(id)) {
            let other = self.compared.iter().find(|id| !matches(id));
            if let Some(other) = other.filter(|_| self.comparing) {
                *id = other.clone();
                return;
            }
            self.open = None;
            self.help = None;
            self.comparing = false;
            if self.focus == Focus::Table {
                self.focus = Focus::List;
            }
        }
    }

    /// Finds out what was clicked, from where things were last drawn.
    pub fn on_click(&mut self, pos: Position, symbols: &mut Symbols, shared: &mut Shared) {
        let hits = &shared.hits;
        if let Some(action) = hits.button_at(pos) {
            self.plot.apply(action, shared);
        } else if hits.help.contains(pos) {
            self.toggle_help(shared);
        } else if hits.search.contains(pos) {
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
            let fields = self.fields(symbols).len();
            if let Some(index) = item_at(hits.table, pos, &self.table_state, fields, 1) {
                self.table_state.select(Some(index));
            }
        }
    }

    /// Scrolls whatever is under the mouse. `delta` is -1 for up and 1 for
    /// down.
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
            let fields = self.fields(symbols).len();
            move_selection(&mut self.table_state, fields, delta);
        } else if shared.hits.plot.contains(pos) {
            self.plot.scroll(delta);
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
        self.compared.retain(|id| listed.contains(id.as_str()));
        self.comparing &= !self.compared.is_empty();
        self.close(|id| !listed.contains(id));
        let count = self.rows(symbols).len();
        clamp_selection(&mut self.list_state, count);
    }

    /// Goes to the symbols of a list that was just loaded.
    pub fn on_list_loaded(&mut self) {
        self.focus = Focus::List;
        self.list_state = ListState::default().with_selected(Some(0));
    }
}
