//! The Stocks tab: plots closing prices. Those of plotted stocks are kept up
//! to date without asking, which takes one request a day for each.

use std::collections::HashMap;

// chrono: when prices were downloaded, and the day of a price.
use chrono::{DateTime, Local, NaiveDate};
// ratatui: keys, a position on the screen, and the selection of a list.
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent},
    layout::Position,
    widgets::ListState,
};

use crate::{
    api::{Source, Symbol, fred::SeriesMeta},
    app::Shared,
    lists::{Content, List, ListedStock},
    nav::{Focus, SearchKey, clamp_selection, cycle, item_at, list_key, move_selection},
    plot::{Data, Plot, Plotted},
    report::{Period, ReportKind},
    reports::{Fetch, Key},
    splits::adjust_prices,
    store::session::{SavedStock, StocksSession},
    symbols::Symbols,
    ui::widgets::RESULT_HEIGHT,
};

/// The panels in the order that Tab goes through them.
const ORDER: [Focus; 3] = [Focus::Search, Focus::Results, Focus::List];

/// How many downloads showing all stocks may take without asking first. Tiingo
/// allows 50 an hour.
const MANY_DOWNLOADS: usize = 20;

/// The state of the tab. The symbols are not in it, as Fundamentals uses them
/// too.
pub struct Stocks {
    pub focus: Focus,
    pub plot: Plot,
    /// Selection in the symbols list.
    pub list_state: ListState,
    /// When the plotted prices were downloaded, to notice newer ones.
    shown: HashMap<String, DateTime<Local>>,
    /// While asking whether to show all stocks: the IDs of those that need no
    /// download.
    asking: Option<Vec<String>>,
}

// `..Plot::default()` below fills in all fields that are not named.
impl Default for Stocks {
    /// Starts in the search box, with nothing plotted.
    fn default() -> Self {
        Self {
            focus: Focus::Search,
            plot: Plot {
                overlay_note: " · split-adjusted",
                ..Plot::default()
            },
            list_state: ListState::default(),
            shown: HashMap::new(),
            asking: None,
        }
    }
}

/// The latest close, and its change from the day before.
pub struct Close {
    pub date: NaiveDate,
    pub price: f64,
    pub change_percent: f64,
}

/// The latest price of a plotted stock. `None` without at least two days of
/// prices.
pub fn last_close(p: &Plotted) -> Option<Close> {
    let last = p.points().last()?;
    // Adjusted, so that a split does not look like a crash.
    let [before, now] = p.adjusted.as_ref()?.last_chunk()?;
    Some(Close {
        date: last.date,
        price: last.value,
        change_percent: (now.value / before.value - 1.0) * 100.0,
    })
}

/// Describes a stock the way FRED describes a series, so that both can be
/// plotted with the same code.
fn meta(symbol: &Symbol) -> SeriesMeta {
    SeriesMeta {
        id: symbol.id.clone(),
        title: symbol.name.clone(),
        units: symbol.currency.clone(),
        units_short: symbol.currency.clone(),
        frequency_short: "D".into(),
    }
}

/// The key for a stock's prices in `Reports`.
fn prices(id: &str) -> Key {
    (id.to_string(), ReportKind::Prices)
}

impl Stocks {
    /// Brings back the plot of the last session. `update` loads the prices.
    pub fn restore(&mut self, session: StocksSession, symbols: &Symbols) {
        self.plot
            .show_as(session.range, session.scaling, session.view);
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
    /// Returns what to remember for the next run.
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
            range: self.plot.selected_range,
            scaling: self.plot.scaling,
            view: self.plot.view,
        }
    }

    /// The symbols and what is plotted, as a list without a name.
    pub fn as_list(&self, symbols: &Symbols) -> List {
        let stocks = symbols.entries.iter().map(|e| ListedStock {
            symbol: e.symbol.clone(),
            plotted: self.plot.get(&e.symbol.id).is_some_and(|p| p.visible),
        });
        List {
            name: String::new(),
            description: String::new(),
            range: self.plot.selected_range,
            scaling: self.plot.scaling,
            view: self.plot.view,
            content: Content::Stocks(stocks.collect()),
        }
    }

    /// Shows the symbols of a list, instead of the ones there or added to
    /// them. `update` then loads the prices.
    pub fn load(&mut self, list: &List, add: bool, symbols: &mut Symbols) {
        let Content::Stocks(stocks) = &list.content else {
            return;
        };
        symbols.load(stocks.iter().map(|s| s.symbol.clone()).collect(), |_| !add);
        if !add {
            self.plot.series.clear();
            self.shown.clear();
            self.plot.show_as(list.range, list.scaling, list.view);
            self.list_state = ListState::default();
        }
        for stock in stocks.iter().filter(|s| s.plotted) {
            if self.plot.get(&stock.symbol.id).is_none() {
                self.plot.add(meta(&stock.symbol), true, Data::Idle);
            }
        }
        self.focus = Focus::List;
        if self.list_state.selected().is_none() {
            self.list_state.select(Some(0));
        }
    }

    /// Identifies the selected row, so its text can scroll.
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

    /// The selected symbol. `'a` says that the result borrows from `symbols`
    /// and not from the tab, so the tab can still be changed while it is in
    /// use.
    fn selected_symbol<'a>(&self, symbols: &'a Symbols) -> Option<&'a Symbol> {
        symbols
            .entries
            .get(self.list_state.selected()?)
            .map(|e| &e.symbol)
    }

    /// Fetches the prices that visible stocks lack, and plots new ones.
    pub fn update(&mut self, symbols: &mut Symbols, shared: &mut Shared) {
        let visible = self.plot.series.iter().filter(|p| p.visible);
        let keys: Vec<Key> = visible.map(|p| prices(&p.meta.id)).collect();
        symbols.fetch_reports(&keys, Fetch::Automatic, shared);
        for key in keys {
            let Some(p) = self.plot.get_mut(&key.0) else {
                continue;
            };
            let Some(loaded) = symbols.reports.get(&key) else {
                p.data = if symbols.reports.is_loading(&key) {
                    Data::Loading
                } else {
                    Data::Failed
                };
                continue;
            };
            if self.shown.get(&key.0) != Some(&loaded.fetched) || p.points().is_empty() {
                let points = loaded.report.table(Period::Annual).points(1);
                let splits = symbols.reports.splits(&key.0).unwrap_or_default();
                p.adjusted = Some(adjust_prices(&points, &splits));
                p.data = Data::Ready(points);
                self.shown.insert(key.0, loaded.fetched);
            }
        }
    }

    /// Handles a key: first the search box, then the plot's own keys, then the
    /// panels.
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
            KeyCode::Char('a') => self.toggle_all(symbols, shared),
            KeyCode::Tab => self.focus = cycle(&ORDER, self.focus, 1),
            KeyCode::BackTab => self.focus = cycle(&ORDER, self.focus, -1),
            code if self.focus == Focus::Results => {
                if let Some(index) = symbols.on_results_key(code, shared) {
                    self.select_opened(index, shared);
                }
            }
            code => self.on_list_key(code, symbols, shared),
        }
    }

    /// Goes to a symbol that was just added from the results.
    fn select_opened(&mut self, index: usize, shared: &mut Shared) {
        self.focus = Focus::List;
        self.list_state.select(Some(index));
        shared.status = "Enter plots closing prices, w saves the symbol".into();
    }

    /// Handles a key in the list of symbols.
    fn on_list_key(&mut self, code: KeyCode, symbols: &mut Symbols, shared: &mut Shared) {
        let count = symbols.entries.len();
        let page = usize::from(shared.hits.list.height);
        if list_key(&mut self.list_state, count, page, code) {
            return;
        }
        let Some(symbol) = self.selected_symbol(symbols).cloned() else {
            return;
        };
        match code {
            KeyCode::Enter => self.toggle_plot(&symbol, symbols, shared),
            KeyCode::Char('r') => {
                symbols.fetch_reports(&[prices(&symbol.id)], Fetch::Again, shared);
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
        self.shown.remove(id);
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

    /// Hides all stocks, or shows all if none is showing. Hiding also stops
    /// downloads that have not begun, and showing asks before it needs many.
    fn toggle_all(&mut self, symbols: &mut Symbols, shared: &mut Shared) {
        if self.plot.series.iter().any(|p| p.visible) {
            for p in &mut self.plot.series {
                p.visible = false;
            }
            let ids = self.plot.series.iter().map(|p| p.meta.id.clone());
            symbols.stop_waiting(Source::Tiingo, &ids.collect::<Vec<_>>());
            shared.status = "All stocks are hidden, a shows them".into();
            return;
        }
        let ids: Vec<String> = symbols
            .entries
            .iter()
            .map(|e| e.symbol.id.clone())
            .collect();
        if ids.is_empty() {
            shared.status = "There are no stocks to show yet".into();
            return;
        }
        let ready = ids
            .iter()
            .filter(|id| symbols.reports.is_ready(&prices(id), shared.today));
        let ready: Vec<String> = ready.cloned().collect();
        if ids.len() - ready.len() > MANY_DOWNLOADS && symbols.has(Source::Tiingo) {
            self.asking = Some(ready);
        } else {
            self.show(&ids, symbols, shared);
        }
    }

    /// The question about many downloads, while it waits for an answer.
    pub fn question(&self, symbols: &Symbols) -> Option<String> {
        let ready = self.asking.as_ref()?.len();
        let missing = symbols.entries.len() - ready;
        let only_ready = match ready {
            0 => String::new(),
            n => format!(", o = only {n} here"),
        };
        Some(format!(
            "Download {missing} stocks? The limit is 50 an hour. y = yes{only_ready}, other = no"
        ))
    }

    /// Whether the next key answers that question.
    pub fn is_asking(&self) -> bool {
        self.asking.is_some()
    }

    /// Handles the key that answers it.
    pub fn on_answer(&mut self, code: KeyCode, symbols: &mut Symbols, shared: &mut Shared) {
        let ready = self.asking.take().unwrap_or_default();
        match code {
            KeyCode::Char('y') => {
                let ids: Vec<String> = symbols
                    .entries
                    .iter()
                    .map(|e| e.symbol.id.clone())
                    .collect();
                self.show(&ids, symbols, shared);
            }
            KeyCode::Char('o') if !ready.is_empty() => self.show(&ready, symbols, shared),
            _ => shared.status = "Nothing changed".into(),
        }
    }

    /// Plots these stocks, and tries failed downloads again. `update` then loads
    /// the prices that are missing.
    fn show(&mut self, ids: &[String], symbols: &mut Symbols, shared: &mut Shared) {
        let mut failed = Vec::new();
        for entry in symbols
            .entries
            .iter()
            .filter(|e| ids.contains(&e.symbol.id))
        {
            match self.plot.get_mut(&entry.symbol.id) {
                Some(p) => {
                    p.visible = true;
                    if p.data == Data::Failed {
                        failed.push(prices(&entry.symbol.id));
                    }
                }
                None => self.plot.add(meta(&entry.symbol), true, Data::Idle),
            }
        }
        shared.status = match ids.len() {
            1 => "Showing 1 stock, a hides it".into(),
            n => format!("Showing {n} stocks, a hides them"),
        };
        if !failed.is_empty() {
            symbols.fetch_reports(&failed, Fetch::Asked, shared);
        }
    }

    /// `update` then loads the prices, if needed.
    /// Plots a stock, shows or hides it, or tries a failed download again.
    fn toggle_plot(&mut self, symbol: &Symbol, symbols: &mut Symbols, shared: &mut Shared) {
        match self.plot.get_mut(&symbol.id) {
            Some(p) if p.data == Data::Failed => {
                p.visible = true;
                symbols.fetch_reports(&[prices(&symbol.id)], Fetch::Asked, shared);
            }
            Some(p) => p.visible = !p.visible,
            None => self.plot.add(meta(symbol), true, Data::Idle),
        }
    }

    /// Finds out what was clicked, from where things were last drawn.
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
            move_selection(&mut self.list_state, symbols.entries.len(), delta);
        } else if shared.hits.plot.contains(pos) {
            self.plot.scroll(delta);
        }
    }
}
