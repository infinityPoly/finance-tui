//! The Stocks tab: plot closing prices and fetch quotes. Nothing is fetched
//! until asked for, because the free plan allows few requests a day.

use std::collections::{HashMap, HashSet};

use ratatui::{
    crossterm::event::{KeyCode, KeyEvent},
    layout::Position,
    widgets::ListState,
};

use crate::{
    api::{
        alpha_vantage::{Interval, Quote, Request, Symbol},
        fred::SeriesMeta,
    },
    app::Shared,
    nav::{Focus, SearchKey, clamp_selection, cycle, item_at, move_selection},
    plot::{Data, Plot},
    series::Point,
    store::session::{SavedStock, StocksSession},
    symbols::Symbols,
    ui::widgets::RESULT_HEIGHT,
};

const ORDER: [Focus; 3] = [Focus::Search, Focus::Results, Focus::List];

pub struct Stocks {
    pub focus: Focus,
    pub plot: Plot,
    pub interval: Interval,
    /// Selection in the symbols list.
    pub list_state: ListState,
    pub quotes: HashMap<String, Quote>,
    /// Data for plotted symbols at the intervals not shown at the moment.
    other_intervals: HashMap<(String, Interval), Data>,
    /// Prices being fetched again while the old ones stay on screen.
    refreshing: HashSet<(String, Interval)>,
}

impl Default for Stocks {
    fn default() -> Self {
        Self {
            focus: Focus::Search,
            plot: Plot::default(),
            interval: Interval::default(),
            list_state: ListState::default(),
            quotes: HashMap::new(),
            other_intervals: HashMap::new(),
            refreshing: HashSet::new(),
        }
    }
}

fn meta(symbol: &Symbol) -> SeriesMeta {
    SeriesMeta {
        id: symbol.id.clone(),
        title: symbol.name.clone(),
        units: symbol.currency.clone(),
        units_short: symbol.currency.clone(),
        frequency_short: String::new(),
    }
}

impl Stocks {
    pub fn restore(&mut self, session: StocksSession, symbols: &Symbols) {
        self.plot.selected_range = session.range;
        self.plot.scaling = session.scaling;
        self.plot.view = session.view;
        self.show_interval(session.interval);
        for stock in session.plotted {
            if let Some(entry) = symbols.entries.iter().find(|e| e.symbol.id == stock.symbol) {
                self.plot
                    .add(meta(&entry.symbol), stock.visible, Data::Idle);
            }
        }
        if !symbols.entries.is_empty() {
            self.focus = Focus::List;
            self.list_state.select(Some(0));
        }
    }

    /// Unsaved symbols are forgotten on quitting, so their plots are too.
    pub fn session(&self, symbols: &Symbols) -> StocksSession {
        let is_saved = |id: &str| symbols.entries.iter().any(|e| e.saved && e.symbol.id == id);
        StocksSession {
            plotted: self
                .plot
                .series
                .iter()
                .filter(|p| is_saved(&p.meta.id))
                .map(|p| SavedStock {
                    symbol: p.meta.id.clone(),
                    visible: p.visible,
                })
                .collect(),
            interval: self.interval,
            range: self.plot.selected_range,
            scaling: self.plot.scaling,
            view: self.plot.view,
        }
    }

    pub fn selected_id(&self, symbols: &Symbols) -> Option<String> {
        match self.focus {
            Focus::Results => symbols
                .results
                .get(symbols.results_state.selected()?)
                .map(|s| s.id.clone()),
            Focus::List => self.selected_symbol(symbols).map(|s| s.id.clone()),
            _ => None,
        }
    }

    fn selected_symbol<'a>(&self, symbols: &'a Symbols) -> Option<&'a Symbol> {
        symbols
            .entries
            .get(self.list_state.selected()?)
            .map(|e| &e.symbol)
    }

    pub fn on_prices(
        &mut self,
        symbol: &str,
        interval: Interval,
        result: Result<Vec<Point>, String>,
        shared: &mut Shared,
    ) {
        let data = match result {
            Ok(points) => {
                shared.status = format!(
                    "Loaded {symbol} ({} {} prices)",
                    points.len(),
                    interval.label().to_lowercase()
                );
                Data::Ready(points)
            }
            Err(error) => {
                shared.status = format!("{symbol}: {error}");
                Data::Failed
            }
        };
        let refreshed = self.refreshing.remove(&(symbol.to_string(), interval));
        if refreshed && data == Data::Failed {
            return; // keep the prices that are there
        }
        let Some(p) = self.plot.get_mut(symbol) else {
            return; // removed while loading
        };
        if interval == self.interval {
            p.data = data;
        } else {
            self.other_intervals
                .insert((symbol.to_string(), interval), data);
        }
    }

    pub fn on_quote(&mut self, symbol: String, result: Result<Quote, String>, shared: &mut Shared) {
        match result {
            Ok(quote) => {
                shared.status = format!(
                    "{symbol}: {} ({:+.2}%) on {}",
                    quote.price, quote.change_percent, quote.date
                );
                self.quotes.insert(symbol, quote);
            }
            Err(error) => shared.status = format!("{symbol} quote: {error}"),
        }
    }

    pub fn on_key(&mut self, key: KeyEvent, symbols: &mut Symbols, shared: &mut Shared) {
        if self.focus == Focus::Search {
            match symbols.on_search_key(key, shared) {
                SearchKey::Submit => self.focus = Focus::Results,
                SearchKey::Next if symbols.results.is_empty() => self.focus = Focus::List,
                SearchKey::Next => self.focus = Focus::Results,
                SearchKey::Previous => self.focus = Focus::List,
                SearchKey::Edited => {}
            }
            return;
        }
        if self.plot.on_key(key.code, shared) {
            return;
        }
        match key.code {
            KeyCode::Char('/') => self.focus = Focus::Search,
            KeyCode::Tab => self.focus = cycle(&ORDER, self.focus, 1),
            KeyCode::BackTab => self.focus = cycle(&ORDER, self.focus, -1),
            KeyCode::Char('i') => self.next_interval(shared),
            code if self.focus == Focus::Results => {
                if let Some(index) = symbols.on_results_key(code, shared) {
                    self.select_opened(index, shared);
                }
            }
            code => self.on_list_key(code, symbols, shared),
        }
    }

    fn select_opened(&mut self, index: usize, shared: &mut Shared) {
        self.focus = Focus::List;
        self.list_state.select(Some(index));
        shared.status = "Enter plots prices, p gets the latest quote, w saves the symbol".into();
    }

    fn on_list_key(&mut self, code: KeyCode, symbols: &mut Symbols, shared: &mut Shared) {
        let count = symbols.entries.len();
        match code {
            KeyCode::Up | KeyCode::Char('k') => {
                return move_selection(&mut self.list_state, count, -1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                return move_selection(&mut self.list_state, count, 1);
            }
            _ => {}
        }
        let Some(symbol) = self.selected_symbol(symbols).cloned() else {
            return;
        };
        match code {
            KeyCode::Enter => self.toggle_plot(&symbol, symbols, shared),
            KeyCode::Char('r') => self.load(&symbol, symbols, shared),
            KeyCode::Char('p') => {
                if symbols.send(
                    Request::Quote {
                        symbol: symbol.id.clone(),
                    },
                    shared,
                ) {
                    shared.status = format!("Getting the latest quote for {}...", symbol.id);
                }
            }
            KeyCode::Char('w') => {
                if let Some(index) = self.list_state.selected() {
                    symbols.toggle_saved(index, shared);
                }
            }
            KeyCode::Char('d') => {
                if let Some(index) = self.list_state.selected() {
                    symbols.remove(index, shared);
                }
                self.forget(&symbol.id);
                clamp_selection(&mut self.list_state, symbols.entries.len());
            }
            _ => {}
        }
    }

    /// Drops everything about a symbol that is no longer listed.
    fn forget(&mut self, id: &str) {
        self.plot.series.retain(|p| p.meta.id != id);
        self.other_intervals.retain(|(symbol, _), _| symbol != id);
        self.quotes.remove(id);
    }

    /// Catches up with symbols removed in the Fundamentals tab.
    pub fn drop_removed(&mut self, symbols: &Symbols) {
        let gone: Vec<String> = self
            .plot
            .series
            .iter()
            .map(|p| p.meta.id.clone())
            .filter(|id| symbols.entries.iter().all(|e| e.symbol.id != *id))
            .collect();
        for id in gone {
            self.forget(&id);
        }
        clamp_selection(&mut self.list_state, symbols.entries.len());
    }

    fn toggle_plot(&mut self, symbol: &Symbol, symbols: &mut Symbols, shared: &mut Shared) {
        match self.plot.get_mut(&symbol.id) {
            Some(p) if matches!(p.data, Data::Ready(_) | Data::Loading) => p.visible = !p.visible,
            _ => self.load(symbol, symbols, shared),
        }
    }

    /// Fetches prices at the current interval. Any already shown stay until
    /// the new ones arrive.
    fn load(&mut self, symbol: &Symbol, symbols: &mut Symbols, shared: &mut Shared) {
        let key = (symbol.id.clone(), self.interval);
        let current = self.plot.get(&symbol.id).map(|p| &p.data);
        let has_prices = matches!(current, Some(Data::Ready(_)));
        if current == Some(&Data::Loading) || self.refreshing.contains(&key) {
            return;
        }
        let request = Request::Prices {
            symbol: symbol.id.clone(),
            interval: self.interval,
        };
        if !symbols.send(request, shared) {
            return;
        }
        shared.status = format!(
            "Loading {} prices for {}...",
            self.interval.label().to_lowercase(),
            symbol.id
        );
        if has_prices {
            self.refreshing.insert(key);
            return;
        }
        match self.plot.get_mut(&symbol.id) {
            Some(p) => {
                p.data = Data::Loading;
                p.visible = true;
            }
            None => self.plot.add(meta(symbol), true, Data::Loading),
        }
    }

    fn next_interval(&mut self, shared: &mut Shared) {
        self.show_interval(self.interval.next());
        let waiting = self.plot.series.iter().any(|p| p.data == Data::Idle);
        let hint = if waiting {
            ". Press Enter on a symbol to load them"
        } else {
            ""
        };
        shared.status = format!("{} prices{hint}", self.interval.label());
    }

    /// Switches interval, keeping what is already loaded for the others.
    fn show_interval(&mut self, interval: Interval) {
        let previous = std::mem::replace(&mut self.interval, interval);
        for p in &mut self.plot.series {
            let id = p.meta.id.clone();
            let data = self
                .other_intervals
                .remove(&(id.clone(), interval))
                .unwrap_or(Data::Idle);
            self.other_intervals
                .insert((id, previous), std::mem::replace(&mut p.data, data));
        }
        self.plot.range_locked = (interval == Interval::Daily).then_some(
            "Daily prices always show all 100 days the free plan offers; press i for longer ranges",
        );
    }

    pub fn on_click(&mut self, pos: Position, symbols: &mut Symbols, shared: &mut Shared) {
        let hits = &shared.hits;
        if let Some(action) = hits.button_at(pos) {
            self.plot.apply(action, shared);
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
                    self.select_opened(index, shared);
                }
            }
        } else if hits.list.contains(pos) {
            self.focus = Focus::List;
            let clicked = item_at(hits.list, pos, &self.list_state, symbols.entries.len(), 1);
            if clicked.is_some() {
                self.list_state.select(clicked);
                self.on_list_key(KeyCode::Enter, symbols, shared);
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
            move_selection(&mut self.list_state, symbols.entries.len(), delta);
        } else if shared.hits.plot.contains(pos) {
            self.plot.scroll(delta);
        }
    }
}
