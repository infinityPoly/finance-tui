//! The FRED tab: search for series and plot them.

use std::sync::mpsc::Sender;

// ratatui: keys, a position on the screen, and the selection of a list.
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent},
    layout::Position,
    widgets::ListState,
};

use crate::{
    api::fred::{Request, Response, SeriesMeta},
    app::Shared,
    lists::{Content, List},
    nav::{Focus, SearchBox, SearchKey, clamp_selection, cycle, item_at, list_key, move_selection},
    plot::{Data, Plot},
    store::session::{SavedSeries, Session},
    ui::widgets::RESULT_HEIGHT,
};

/// The panels in the order that Tab goes through them.
const ORDER: [Focus; 3] = [Focus::Search, Focus::Results, Focus::List];

/// The state of the tab.
pub struct Fred {
    pub focus: Focus,
    pub search: SearchBox,
    pub results: Vec<SeriesMeta>,
    pub results_state: ListState,
    pub plot: Plot,
    /// Selection in the list of plotted series.
    pub list_state: ListState,
    search_id: u64,
    requests: Sender<Request>,
}

impl Fred {
    /// An empty tab. `requests` leads to the thread that downloads from FRED.
    pub fn new(requests: Sender<Request>) -> Self {
        Self {
            focus: Focus::Search,
            search: SearchBox::default(),
            results: Vec::new(),
            results_state: ListState::default(),
            plot: Plot::default(),
            list_state: ListState::default(),
            search_id: 0,
            requests,
        }
    }

    /// Plots what the last session had, downloading the data again.
    pub fn restore(&mut self, session: &Session, shared: &mut Shared) {
        self.plot
            .show_as(session.range, session.scaling, session.view);
        for saved in &session.series {
            self.add(saved.meta.clone(), saved.visible, shared);
        }
    }

    /// The plotted series, for the session file or for a list.
    pub fn saved_series(&self) -> Vec<SavedSeries> {
        let series = self.plot.series.iter();
        series
            .map(|p| SavedSeries {
                meta: p.meta.clone(),
                visible: p.visible,
            })
            .collect()
    }

    /// What is plotted, as a list without a name.
    pub fn as_list(&self) -> List {
        List {
            name: String::new(),
            description: String::new(),
            range: self.plot.selected_range,
            scaling: self.plot.scaling,
            view: self.plot.view,
            content: Content::Fred(self.saved_series()),
        }
    }

    /// Plots the series of a list, instead of the ones there or added to them.
    pub fn load(&mut self, list: &List, add: bool, shared: &mut Shared) {
        let Content::Fred(series) = &list.content else {
            return;
        };
        let mut old = Vec::new();
        if !add {
            old = std::mem::take(&mut self.plot.series);
            self.plot.show_as(list.range, list.scaling, list.view);
            self.list_state.select(None);
        }
        for SavedSeries { meta, visible } in series {
            if self.plot.get(&meta.id).is_some() {
                continue;
            }
            // Do not download again what is there already.
            let known = old.iter_mut().find(|p| p.meta.id == meta.id);
            match known.filter(|p| p.data != Data::Failed) {
                Some(p) => {
                    let data = std::mem::replace(&mut p.data, Data::Idle);
                    self.plot.add(meta.clone(), *visible, data);
                }
                None => self.add(meta.clone(), *visible, shared),
            }
        }
        self.focus = Focus::List;
        if self.list_state.selected().is_none() {
            self.list_state.select(Some(0));
        }
    }

    /// Removes all series from the plot.
    pub fn clear(&mut self) {
        self.plot.series.clear();
        self.list_state = ListState::default();
    }

    /// Identifies the selected row, so its text can scroll.
    pub fn selected_id(&self) -> Option<String> {
        match self.focus {
            Focus::Results => self
                .results
                .get(self.results_state.selected()?)
                .map(|s| s.id.clone()),
            Focus::List => self
                .plot
                .series
                .get(self.list_state.selected()?)
                .map(|p| p.meta.id.clone()),
            _ => None,
        }
    }

    /// Gives a request to the download thread. That only fails if the thread is
    /// gone.
    fn send(&self, request: Request, shared: &mut Shared) {
        if self.requests.send(request).is_err() {
            shared.status = "The download thread has stopped; please restart".into();
        }
    }

    /// Plots a series and asks for its data, which arrives later in
    /// `on_response`.
    pub fn add(&mut self, meta: SeriesMeta, visible: bool, shared: &mut Shared) {
        self.send(
            Request::Load {
                series_id: meta.id.clone(),
            },
            shared,
        );
        self.plot.add(meta, visible, Data::Loading);
        if self.list_state.selected().is_none() {
            self.list_state.select(Some(0));
        }
    }

    /// Takes in an answer from FRED. Each arm of the `match` is one case, and
    /// the `if` after a pattern narrows it further.
    pub fn on_response(&mut self, response: Response, shared: &mut Shared) {
        match response {
            Response::Search { id, .. } if id != self.search_id => {}
            Response::Search {
                result: Ok(results),
                ..
            } => {
                shared.status = match results.len() {
                    0 if self.search.query.contains('*') => {
                        "No series found. The parts must be in order, and a long one a whole word"
                            .into()
                    }
                    0 => format!("No series found for \"{}\"", self.search.query),
                    n => format!("{n} results. Enter or click adds one to the plot"),
                };
                self.results_state = ListState::default();
                if !results.is_empty() {
                    self.results_state.select(Some(0));
                }
                self.results = results;
            }
            Response::Search {
                result: Err(error), ..
            } => shared.status = format!("Search failed: {error}"),
            Response::Load { series_id, result } => {
                let Some(p) = self.plot.get_mut(&series_id) else {
                    return; // removed while loading
                };
                match result {
                    Ok(points) => {
                        shared.status =
                            format!("Loaded {series_id} ({} observations)", points.len());
                        p.data = Data::Ready(points);
                    }
                    Err(error) => {
                        shared.status = format!("{series_id}: {error}. Press Enter on it to retry");
                        p.data = Data::Failed;
                    }
                }
            }
        }
    }

    /// Handles a key: first the search box, then the plot's own keys, then the
    /// panels.
    pub fn on_key(&mut self, key: KeyEvent, shared: &mut Shared) {
        if self.focus == Focus::Search {
            match self.search.on_key(key) {
                SearchKey::Submit => self.start_search(shared),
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
            KeyCode::Enter => self.activate(shared),
            KeyCode::Char('d') if self.focus == Focus::List => self.remove_selected(shared),
            code if self.focus == Focus::Results => {
                let page = usize::from(shared.hits.results.height / RESULT_HEIGHT);
                list_key(&mut self.results_state, self.results.len(), page, code);
            }
            code => {
                let page = usize::from(shared.hits.list.height);
                list_key(&mut self.list_state, self.plot.series.len(), page, code);
            }
        }
    }

    /// Finds out what was clicked, from where things were last drawn.
    pub fn on_click(&mut self, pos: Position, shared: &mut Shared) {
        let hits = &shared.hits;
        if let Some(action) = hits.button_at(pos) {
            self.plot.apply(action, shared);
        } else if hits.search.contains(pos) {
            self.focus = Focus::Search;
        } else if hits.results.contains(pos) {
            self.focus = Focus::Results;
            if let Some(i) = item_at(
                hits.results,
                pos,
                &self.results_state,
                self.results.len(),
                RESULT_HEIGHT,
            ) {
                self.results_state.select(Some(i));
                self.activate(shared);
            }
        } else if hits.list.contains(pos) {
            self.focus = Focus::List;
            if let Some(i) = item_at(hits.list, pos, &self.list_state, self.plot.series.len(), 1) {
                self.list_state.select(Some(i));
                self.activate(shared);
            }
        }
    }

    /// Scrolls whatever is under the mouse. `delta` is -1 for up and 1 for
    /// down.
    pub fn on_wheel(&mut self, pos: Position, delta: isize, shared: &mut Shared) {
        if shared.hits.results.contains(pos) {
            self.move_selection(Focus::Results, delta);
        } else if shared.hits.list.contains(pos) {
            self.move_selection(Focus::List, delta);
        } else if shared.hits.plot.contains(pos) {
            self.plot.scroll(delta);
        }
    }

    /// Moves the selection in the results or in the plotted series.
    fn move_selection(&mut self, list: Focus, delta: isize) {
        match list {
            Focus::Results => move_selection(&mut self.results_state, self.results.len(), delta),
            _ => move_selection(&mut self.list_state, self.plot.series.len(), delta),
        }
    }

    /// Sends the search. Its number tells its answer from those of earlier
    /// searches.
    fn start_search(&mut self, shared: &mut Shared) {
        let text = self.search.query.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.search_id += 1;
        shared.status = format!("Searching for \"{text}\"...");
        self.focus = Focus::Results;
        self.send(
            Request::Search {
                id: self.search_id,
                text,
            },
            shared,
        );
    }

    /// What Enter and a click do: plot a result, show or hide a series, or try
    /// a failed one again.
    fn activate(&mut self, shared: &mut Shared) {
        if self.focus == Focus::Results {
            let Some(meta) = self
                .results_state
                .selected()
                .and_then(|i| self.results.get(i))
                .cloned()
            else {
                return;
            };
            if let Some(p) = self.plot.get_mut(&meta.id) {
                p.visible = true;
                shared.status = format!("{} is already plotted", meta.id);
            } else {
                shared.status = format!("Loading {}...", meta.id);
                self.add(meta, true, shared);
            }
            return;
        }
        let Some(p) = self
            .list_state
            .selected()
            .and_then(|i| self.plot.series.get_mut(i))
        else {
            return;
        };
        if p.data == Data::Failed {
            p.data = Data::Loading;
            let series_id = p.meta.id.clone();
            shared.status = format!("Loading {series_id}...");
            self.send(Request::Load { series_id }, shared);
        } else {
            p.visible = !p.visible;
        }
    }

    /// Takes the selected series out of the plot.
    fn remove_selected(&mut self, shared: &mut Shared) {
        let Some(index) = self
            .list_state
            .selected()
            .filter(|i| *i < self.plot.series.len())
        else {
            return;
        };
        let removed = self.plot.series.remove(index);
        shared.status = format!("Removed {}", removed.meta.id);
        clamp_selection(&mut self.list_state, self.plot.series.len());
    }
}
