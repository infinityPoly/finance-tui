//! What Stocks and Fundamentals share: symbol search, the list of symbols,
//! prices and reports, and the queues of requests for them.

use std::{collections::VecDeque, sync::mpsc::Sender};

// ratatui: keys, and `ListState` for the selection in the results.
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent},
    widgets::ListState,
};

use crate::{
    api::{Failure, NewReports, Request, Response, Source, Symbol, sec::NAMES_LIMIT},
    app::Shared,
    nav::{SearchBox, SearchKey, list_key},
    pattern::Pattern,
    reports::{Download, Fetch, Key, Reports},
    store::reports::ReportStore,
    ui::widgets::RESULT_HEIGHT,
};

/// A symbol in the list that Stocks and Fundamentals share.
pub struct Entry {
    pub symbol: Symbol,
    /// Saved entries are remembered between runs.
    pub saved: bool,
}

/// The search, the listed symbols and their reports, in one place for both
/// tabs.
pub struct Symbols {
    pub search: SearchBox,
    pub results: Vec<Symbol>,
    pub results_state: ListState,
    pub entries: Vec<Entry>,
    pub reports: Reports,
    search_id: u64,
    /// The text of the last search.
    searched: String,
    queues: Vec<Queue>,
}

/// Requests to one source.
struct Queue {
    source: Source,
    /// `None` when the source has not been set up.
    requests: Option<Sender<Request>>,
    /// Only one request is out at a time, so that the rest can be dropped
    /// when a limit is reached or a symbol is removed.
    waiting: VecDeque<Request>,
    in_flight: bool,
}

/// Where to send requests for each source, if it has been set up.
#[derive(Default)]
pub struct Senders {
    pub sec: Option<Sender<Request>>,
    pub tiingo: Option<Sender<Request>>,
    pub fred: Option<Sender<Request>>,
    pub etfs: Option<Sender<Request>>,
    pub firms: Option<Sender<Request>>,
    pub names: Option<Sender<Request>>,
}

impl Symbols {
    /// Makes an empty list of symbols, and a queue of requests for each source.
    pub fn new(mut senders: Senders, store: ReportStore) -> Self {
        Self {
            search: SearchBox::default(),
            results: Vec::new(),
            results_state: ListState::default(),
            entries: Vec::new(),
            reports: Reports::new(store),
            search_id: 0,
            searched: String::new(),
            queues: Source::ALL
                .map(|source| Queue {
                    source,
                    requests: match source {
                        Source::Sec => senders.sec.take(),
                        Source::Tiingo => senders.tiingo.take(),
                        Source::Fred => senders.fred.take(),
                        Source::SecEtf => senders.etfs.take(),
                        Source::Sec13f => senders.firms.take(),
                        Source::SecNames => senders.names.take(),
                    },
                    waiting: VecDeque::new(),
                    in_flight: false,
                })
                .into(),
        }
    }

    /// Lists the symbols of the last session.
    pub fn restore(&mut self, symbols: Vec<Symbol>) {
        self.entries = symbols
            .into_iter()
            .map(|symbol| Entry {
                symbol,
                saved: true,
            })
            .collect();
    }

    /// Lists these symbols, instead of those that `replaces` picks. They are
    /// kept for the next run.
    pub fn load(&mut self, wanted: Vec<Symbol>, replaces: impl Fn(&Symbol) -> bool) {
        let entries = std::mem::take(&mut self.entries);
        // `partition` puts those for which this is true in the first list.
        let (old, kept): (Vec<_>, Vec<_>) = entries.into_iter().partition(|e| replaces(&e.symbol));
        self.entries = kept;
        for Entry { symbol, .. } in old {
            if wanted.iter().all(|w| w.id != symbol.id) {
                self.stop_reports(Some(&symbol.id));
            }
        }
        for symbol in wanted {
            match self.entries.iter_mut().find(|e| e.symbol.id == symbol.id) {
                Some(entry) => entry.saved = true,
                None => self.entries.push(Entry {
                    symbol,
                    saved: true,
                }),
            }
        }
    }

    /// Marks the symbols that `wanted` picks as saved.
    pub fn keep(&mut self, wanted: impl Fn(&Symbol) -> bool) {
        for entry in self.entries.iter_mut().filter(|e| wanted(&e.symbol)) {
            entry.saved = true;
        }
    }

    /// The symbols to remember for the next run. `clone` copies them, as the
    /// list keeps its own.
    pub fn saved(&self) -> Vec<Symbol> {
        self.entries
            .iter()
            .filter(|e| e.saved)
            .map(|e| e.symbol.clone())
            .collect()
    }

    /// Whether a source has been set up with a key or an email address.
    pub fn has(&self, source: Source) -> bool {
        let queue = self.queues.iter().find(|q| q.source == source);
        queue.is_some_and(|q| q.requests.is_some())
    }

    /// The queue of a source, to change.
    fn queue(&mut self, source: Source) -> &mut Queue {
        let queue = self.queues.iter_mut().find(|q| q.source == source);
        queue.expect("every source has a queue")
    }

    /// Queues a request. Returns whether it could.
    pub fn send(&mut self, source: Source, request: Request, shared: &mut Shared) -> bool {
        if !self.has(source) {
            shared.status = source.setup().into();
            return false;
        }
        self.queue(source).waiting.push_back(request);
        self.send_next(source, shared);
        true
    }

    /// Sends the oldest waiting request, unless one is still out.
    fn send_next(&mut self, source: Source, shared: &mut Shared) {
        let queue = self.queue(source);
        if queue.in_flight {
            return;
        }
        let (Some(requests), Some(request)) = (&queue.requests, queue.waiting.pop_front()) else {
            return;
        };
        if requests.send(request).is_err() {
            shared.status = "The download thread has stopped; please restart".into();
            return;
        }
        queue.in_flight = true;
    }

    /// Notes that an answer has arrived and sends the next request. If a limit
    /// is reached, returns failed answers for all requests that wait.
    pub fn on_answer(&mut self, response: &Response, shared: &mut Shared) -> Vec<Response> {
        let source = response.source();
        let queue = self.queue(source);
        queue.in_flight = false;
        if let Some(failure) = response.failure().filter(|failure| failure.limited) {
            let waiting = queue.waiting.drain(..);
            return waiting.map(|r| r.fail(source, failure.clone())).collect();
        }
        self.send_next(source, shared);
        Vec::new()
    }

    /// Downloads whatever these reports still need.
    pub fn fetch_reports(&mut self, wanted: &[Key], fetch: Fetch, shared: &mut Shared) {
        let needed = self.reports.needed(wanted, fetch, shared.today);
        self.download(needed, shared);
    }

    /// Asks the sources for what is needed, and says so in the status line.
    fn download(&mut self, needed: Vec<Download>, shared: &mut Shared) {
        let mut names: Vec<&str> = Vec::new();
        let mut missing = None;
        for (symbol, source) in needed {
            let request = Request::Reports {
                symbol: symbol.clone(),
            };
            if !self.send(source, request, shared) {
                missing = Some(source.setup());
                self.reports.cancel((symbol, source), source.setup());
            } else if !names.contains(&source.name()) {
                names.push(source.name());
            }
        }
        if let Some(setup) = missing {
            shared.status = setup.into();
        } else if !names.is_empty() {
            shared.status = format!("Getting data from {}...", names.join(" and "));
        }
    }

    /// Takes in the answer to a download, and reports it in the status line.
    /// May then ask for the exchange rate that goes with a company's reports.
    pub fn on_reports(
        &mut self,
        download: Download,
        result: Result<NewReports, Failure>,
        shared: &mut Shared,
    ) {
        let result = result.map_err(|failure| failure.message);
        let symbol = download.0.clone();
        if let Some(message) = self.reports.on_answer(download, result) {
            let left: usize = self
                .queues
                .iter()
                .map(|q| q.waiting.len() + usize::from(q.in_flight))
                .sum();
            shared.status = match left {
                0 => message,
                n => format!("{message} · {n} more to get"),
            };
            // Only a company's reports tell which currency it uses.
            let rate = self.reports.needed_rate(&symbol, shared.today);
            if !rate.is_empty() {
                self.download(rate, shared);
            }
        }
    }

    /// Drops the requests for these symbols that still wait to be sent to a
    /// source. One that is on its way goes on.
    pub fn stop_waiting(&mut self, source: Source, ids: &[String]) {
        let reports = &mut self.reports;
        for queue in self.queues.iter_mut().filter(|q| q.source == source) {
            queue.waiting.retain(|request| match request {
                Request::Reports { symbol } if ids.contains(symbol) => {
                    reports.stop(&(symbol.clone(), source));
                    false
                }
                _ => true,
            });
        }
    }

    /// Forgets reports, for one symbol or all, and stops getting more.
    pub fn stop_reports(&mut self, symbol: Option<&str>) {
        self.reports.forget(symbol);
        for queue in &mut self.queues {
            queue.waiting.retain(|request| match request {
                Request::Reports { symbol: id } => symbol.is_some_and(|symbol| symbol != id),
                Request::Search { .. } => true,
            });
        }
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
            shared.status = format!("Searching for \"{text}\"...");
            // Tiingo only finds text without gaps, and at most 100 names.
            let has_gaps = Pattern::new(&text).has_gaps();
            let source = if has_gaps && self.has(Source::SecNames) {
                Source::SecNames
            } else {
                Source::Tiingo
            };
            self.searched = text;
            self.send_search(source, shared);
        }
        result
    }

    /// Asks a source for the text that was last searched.
    fn send_search(&mut self, source: Source, shared: &mut Shared) -> bool {
        let request = Request::Search {
            id: self.search_id,
            text: self.searched.clone(),
        };
        self.send(source, request, shared)
    }

    /// Shows the results of a search, or why it failed. If the SEC's lists do
    /// not have it, Tiingo may.
    pub fn on_search(
        &mut self,
        source: Source,
        id: u64,
        result: Result<Vec<Symbol>, Failure>,
        shared: &mut Shared,
    ) {
        if id != self.search_id {
            return; // replaced by a newer search
        }
        let is_empty = result.as_ref().map_or(true, Vec::is_empty);
        if source == Source::SecNames
            && is_empty
            && self.has(Source::Tiingo)
            && self.send_search(Source::Tiingo, shared)
        {
            return;
        }
        match result {
            Ok(results) => {
                shared.status = match results.len() {
                    0 => format!("No symbols found for \"{}\"", self.searched),
                    NAMES_LIMIT => {
                        format!("The first {NAMES_LIMIT} results; add a word to find fewer")
                    }
                    n => format!("{n} results. Enter adds one to Symbols, w also saves it"),
                };
                self.results_state = ListState::default();
                if !results.is_empty() {
                    self.results_state.select(Some(0));
                }
                self.results = results;
            }
            Err(error) => shared.status = format!("Search failed: {}", error.message),
        }
    }

    /// Handles a key in the results list. Returns the index in `entries` of
    /// a symbol that was opened.
    pub fn on_results_key(&mut self, code: KeyCode, shared: &mut Shared) -> Option<usize> {
        match code {
            KeyCode::Enter => return self.open_result(),
            KeyCode::Char('w') => {
                let index = self.open_result()?;
                self.toggle_saved(index, shared);
            }
            _ => {
                let page = usize::from(shared.hits.results.height / RESULT_HEIGHT);
                list_key(&mut self.results_state, self.results.len(), page, code);
            }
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

    /// Saves a symbol for the next run, or stops doing so.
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

    /// Adds a holding to the list, or removes it if it is there. It is kept for
    /// the next run, as the user picked it one by one.
    pub fn toggle(&mut self, symbol: Symbol, shared: &mut Shared) {
        if let Some(index) = self.entries.iter().position(|e| e.symbol.id == symbol.id) {
            self.remove(index, shared);
            return;
        }
        let tabs = if symbol.is_equity() {
            "Stocks and Fundamentals"
        } else {
            "Stocks and ETFs"
        };
        shared.status = format!("Added {} to {tabs}. Enter again removes it", symbol.id);
        self.entries.push(Entry {
            symbol,
            saved: true,
        });
    }

    /// Takes a symbol off the list, together with its reports in memory.
    /// Returns it, so that the tabs can clean up too.
    pub fn remove(&mut self, index: usize, shared: &mut Shared) -> Option<Symbol> {
        if index >= self.entries.len() {
            return None;
        }
        let removed = self.entries.remove(index).symbol;
        self.stop_reports(Some(&removed.id));
        shared.status = format!("Removed {} from Symbols", removed.id);
        Some(removed)
    }
}
