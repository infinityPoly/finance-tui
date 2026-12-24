//! The app as a whole: tabs, shared state, and passing input to the open tab.

use std::{
    path::PathBuf,
    sync::mpsc::Sender,
    time::{Duration, Instant},
};

// chrono: dates. ratatui: key and mouse events, and `Rect` for areas of the
// screen.
use chrono::NaiveDate;
use ratatui::{
    crossterm::event::{
        KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    },
    layout::{Position, Rect},
};

use crate::{
    api::{Response, fred},
    lists::{Kind, List},
    nav::Focus,
    plot::Action,
    store::{reports::ReportStore, session::Session},
    symbols::{Senders, Symbols},
    tabs::{
        fred::Fred,
        fundamentals::Fundamentals,
        lists::{Current, Lists, Wanted},
        stocks::Stocks,
    },
};

/// The tabs, from left to right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Lists,
    Fred,
    Stocks,
    Fundamentals,
}

impl Tab {
    /// All tabs, in the order of the tab bar and of F1 to F4.
    pub const ALL: [Tab; 4] = [Tab::Lists, Tab::Fred, Tab::Stocks, Tab::Fundamentals];

    /// The name in the tab bar.
    pub fn label(self) -> &'static str {
        match self {
            Tab::Lists => "Lists",
            Tab::Fred => "FRED",
            Tab::Stocks => "Stocks",
            Tab::Fundamentals => "Fundamentals",
        }
    }

    /// The tab `delta` places further on. `rem_euclid` is a remainder that is
    /// never negative, so going left from the first tab gives the last.
    fn step(self, delta: isize) -> Self {
        Self::ALL[(self as isize + delta).rem_euclid(Self::ALL.len() as isize) as usize]
    }
}

/// Scrolls the selected row's text when it is too long to fit.
pub struct Marquee {
    /// Characters scrolled so far.
    pub step: usize,
    /// Set by drawing: whether the selected row has text that does not fit.
    pub active: bool,
    row: Option<(Tab, Focus, String)>,
    since: Instant,
}

/// How long the scrolling text stays before it moves by one character.
const MARQUEE_STEP: Duration = Duration::from_millis(150);

/// Where things were last drawn, for mouse hit testing.
#[derive(Default)]
pub struct Hits {
    pub tabs: Vec<(Rect, Tab)>,
    pub search: Rect,
    pub results: Rect,
    pub list: Rect,
    pub table: Rect,
    /// The button that explains the terms.
    pub help: Rect,
    pub plot: Rect,
    pub buttons: Vec<(Rect, Action)>,
}

impl Hits {
    /// What the button under the mouse does, if there is one.
    pub fn button_at(&self, pos: Position) -> Option<Action> {
        self.buttons
            .iter()
            .find(|(rect, _)| rect.contains(pos))
            .map(|(_, action)| *action)
    }
}

/// State that every tab uses.
/// It is apart from the tabs, so that a tab can change both itself and this.
pub struct Shared {
    pub today: NaiveDate,
    pub status: String,
    pub mouse: Option<Position>,
    pub hits: Hits,
    pub marquee: Marquee,
}

/// The whole state of the app. Input changes it, and `ui::draw` shows it:
/// ratatui draws the full screen from it each time.
pub struct App {
    pub tab: Tab,
    pub shared: Shared,
    pub lists: Lists,
    pub fred: Fred,
    pub symbols: Symbols,
    pub stocks: Stocks,
    pub fundamentals: Fundamentals,
    pub quit: bool,
}

/// What `App::new` needs. Tests fill this in with channels of their own, so
/// that they need no network.
pub struct Setup {
    pub fred: Sender<fred::Request>,
    pub stocks: Senders,
    pub today: NaiveDate,
    pub session: Option<Session>,
    pub reports_dir: PathBuf,
    /// The file with the user's own lists.
    pub lists_path: Option<PathBuf>,
}

impl App {
    /// Builds the app, and brings back what the last session had.
    pub fn new(setup: Setup) -> Self {
        let mut app = Self {
            tab: Tab::Lists,
            shared: Shared {
                today: setup.today,
                status: "Enter loads the selected list into its tab".into(),
                mouse: None,
                hits: Hits::default(),
                marquee: Marquee {
                    step: 0,
                    active: false,
                    row: None,
                    since: Instant::now(),
                },
            },
            lists: Lists::new(setup.lists_path),
            fred: Fred::new(setup.fred),
            symbols: Symbols::new(setup.stocks, ReportStore::new(setup.reports_dir)),
            stocks: Stocks::default(),
            fundamentals: Fundamentals::default(),
            quit: false,
        };
        if let Some(session) = setup.session {
            app.fred.restore(&session, &mut app.shared);
            app.lists.loaded = session.lists;
            app.symbols.restore(session.symbols);
            app.fundamentals.restore(session.compared, &app.symbols);
            if let Some(stocks) = session.stocks {
                app.stocks.restore(stocks, &app.symbols);
            }
        }
        if let Some(problem) = &app.lists.library.problem {
            app.shared.status = format!("Could not read your lists: {problem}");
        }
        app
    }

    /// What to remember for the next run.
    pub fn session(&self) -> Session {
        Session {
            series: self.fred.saved_series(),
            range: self.fred.plot.selected_range,
            scaling: self.fred.plot.scaling,
            view: self.fred.plot.view,
            symbols: self.symbols.saved(),
            stocks: Some(self.stocks.session(&self.symbols)),
            compared: self.fundamentals.compared_and_saved(&self.symbols),
            lists: self.lists.loaded.clone(),
        }
    }

    /// What FRED and Stocks hold right now.
    pub fn current(&self) -> Current {
        Current {
            fred: self.fred.as_list(),
            stocks: self.stocks.as_list(&self.symbols),
        }
    }

    /// The kind of lists that the open tab shows.
    pub fn kind(&self) -> Option<Kind> {
        match self.tab {
            Tab::Lists => None,
            Tab::Fred => Some(Kind::Fred),
            Tab::Stocks | Tab::Fundamentals => Some(Kind::Stocks),
        }
    }

    /// Does what the Lists tab has decided, as only the app can reach every
    /// tab.
    fn carry_out(&mut self, wanted: Option<Wanted>) {
        match wanted {
            Some(Wanted::Load(list)) => self.load_list(list, false),
            Some(Wanted::Add(list)) => self.load_list(list, true),
            Some(Wanted::Clear(kind)) => self.clear(kind),
            None => {}
        }
    }

    /// Removes all series or symbols. Downloaded files stay.
    fn clear(&mut self, kind: Kind) {
        match kind {
            Kind::Fred => self.fred.clear(),
            Kind::Stocks => {
                self.symbols.load(Vec::new(), false);
                self.stocks.drop_removed(&self.symbols);
                self.fundamentals.drop_removed(&self.symbols);
            }
        }
        self.lists.loaded.set(kind, None);
        self.shared.status = format!("Cleared {}. F1 has lists to load", kind.label());
    }

    /// Puts a list in its tab, and goes there.
    fn load_list(&mut self, list: List, add: bool) {
        let kind = list.kind();
        // Adding to nothing is the same as loading.
        let add = add && !self.current().of(kind).items().is_empty();
        let tab = match kind {
            Kind::Fred => {
                self.fred.load(&list, add, &mut self.shared);
                Tab::Fred
            }
            Kind::Stocks => {
                self.stocks.load(&list, add, &mut self.symbols);
                self.fundamentals.on_list_loaded();
                Tab::Stocks
            }
        };
        if !add {
            self.lists.loaded.set(kind, Some(list.name.clone()));
        }
        self.open_tab(tab);
        if self.shared.status.is_empty() {
            let verb = if add { "Added" } else { "Loaded" };
            self.shared.status = format!("{verb} the list \"{}\"", list.name);
        }
    }

    /// Opens the form that saves what a tab shows as a list. In the Lists tab,
    /// the selected list tells which tab.
    fn open_save_form(&mut self) {
        let kind = self
            .kind()
            .or_else(|| Some(self.lists.selected()?.kind()))
            .unwrap_or(Kind::Fred);
        let list = self.current().of(kind).clone();
        self.lists.open_form(list, &mut self.shared);
    }

    /// The panel that gets the keys in the open tab.
    pub fn focus(&self) -> Focus {
        match self.tab {
            Tab::Lists => self.lists.focus,
            Tab::Fred => self.fred.focus,
            Tab::Stocks => self.stocks.focus,
            Tab::Fundamentals => self.fundamentals.focus,
        }
    }

    /// Advances the scrolling text, restarting it when the selection changes.
    /// Returns whether the screen needs redrawing.
    pub fn tick(&mut self, now: Instant) -> bool {
        let selected = match self.tab {
            Tab::Lists => self.lists.selected_id(),
            Tab::Fred => self.fred.selected_id(),
            Tab::Stocks => self.stocks.selected_id(&self.symbols),
            Tab::Fundamentals => self.fundamentals.selected_id(&self.symbols),
        };
        let row = selected.map(|id| (self.tab, self.focus(), id));
        let marquee = &mut self.shared.marquee;
        if row != marquee.row {
            marquee.row = row;
            marquee.since = now;
        }
        let elapsed = now.saturating_duration_since(marquee.since);
        let step = (elapsed.as_millis() / MARQUEE_STEP.as_millis()) as usize;
        let changed = step != marquee.step;
        marquee.step = step;
        changed && marquee.active
    }

    /// Passes an answer from FRED to its tab.
    pub fn on_fred(&mut self, response: fred::Response) {
        self.fred.on_response(response, &mut self.shared);
    }

    /// Takes in an answer about stocks. If a request limit was reached, the
    /// requests that were still waiting are answered as failed too.
    pub fn on_stock_data(&mut self, response: Response) {
        let dropped = self.symbols.on_answer(&response, &mut self.shared);
        for response in std::iter::once(response).chain(dropped) {
            self.on_answer(response);
        }
        self.update_stocks();
    }

    /// Lets the Stocks tab get prices, but only while it is open, to save
    /// requests.
    fn update_stocks(&mut self) {
        if self.tab == Tab::Stocks {
            self.stocks.update(&mut self.symbols, &mut self.shared);
        }
    }

    /// Passes one answer to the shared symbols.
    fn on_answer(&mut self, response: Response) {
        let shared = &mut self.shared;
        match response {
            Response::Search { id, result } => self.symbols.on_search(id, result, shared),
            Response::Reports {
                source,
                symbol,
                result,
            } => self.symbols.on_reports((symbol, source), result, shared),
        }
    }

    /// Decides who gets a key. An open form or question comes first, then the
    /// keys that work in every tab, and then the open tab.
    pub fn on_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        if control && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        if self.lists.form.is_some() {
            if self.lists.on_form_key(key, &mut self.shared) == Some(Kind::Stocks) {
                // So that the next run has all that the list has.
                self.symbols.keep_all();
            }
            return;
        }
        if self.lists.is_asking() {
            let wanted = self.lists.on_answer(key.code, &mut self.shared);
            return self.carry_out(wanted);
        }
        if self.tab == Tab::Fundamentals && self.fundamentals.is_confirming() {
            self.fundamentals
                .on_confirm_key(key.code, &mut self.symbols, &mut self.shared);
            return;
        }
        match key.code {
            KeyCode::F(n @ 1..=4) => return self.open_tab(Tab::ALL[usize::from(n) - 1]),
            _ if self.focus() == Focus::Search => {}
            _ if control => return,
            KeyCode::Char('q') => {
                self.quit = true;
                return;
            }
            KeyCode::Char('[') => return self.open_tab(self.tab.step(-1)),
            KeyCode::Char('S') => return self.open_save_form(),
            KeyCode::Char('D') => {
                // Not in the Lists tab, where it could seem to be about lists.
                if let Some(kind) = self.kind() {
                    let wanted = self.lists.clear(self.current().of(kind));
                    self.carry_out(wanted);
                }
                return;
            }
            KeyCode::Char(']') => return self.open_tab(self.tab.step(1)),
            _ => {}
        }
        if self.tab == Tab::Lists {
            let current = self.current();
            let wanted = self.lists.on_key(key.code, &current, &mut self.shared);
            return self.carry_out(wanted);
        }
        let shared = &mut self.shared;
        match self.tab {
            Tab::Lists => {}
            Tab::Fred => self.fred.on_key(key, shared),
            Tab::Stocks => self.stocks.on_key(key, &mut self.symbols, shared),
            Tab::Fundamentals => self.fundamentals.on_key(key, &mut self.symbols, shared),
        }
        self.update_stocks();
    }

    /// Goes to a tab.
    fn open_tab(&mut self, tab: Tab) {
        if tab != self.tab {
            self.tab = tab;
            self.shared.status.clear();
            self.shared.hits = Hits::default(); // the old tab's positions
            // Symbols may have been removed in the other tab.
            self.stocks.drop_removed(&self.symbols);
            self.fundamentals.drop_removed(&self.symbols);
            self.update_stocks();
        }
    }

    /// Remembers where the mouse is, and passes clicks and the wheel to the
    /// open tab.
    pub fn on_mouse(&mut self, mouse: MouseEvent) {
        let pos = Position::new(mouse.column, mouse.row);
        self.shared.mouse = Some(pos);
        let asking = self.lists.form.is_some() || self.lists.is_asking();
        if asking || (self.tab == Tab::Fundamentals && self.fundamentals.is_confirming()) {
            return;
        }
        let shared = &mut self.shared;
        let delta = match mouse.kind {
            MouseEventKind::ScrollUp => -1,
            MouseEventKind::ScrollDown => 1,
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(&(_, tab)) =
                    shared.hits.tabs.iter().find(|(rect, _)| rect.contains(pos))
                {
                    return self.open_tab(tab);
                }
                match self.tab {
                    Tab::Lists => {
                        let current = self.current();
                        let wanted = self.lists.on_click(pos, &current, &mut self.shared);
                        return self.carry_out(wanted);
                    }
                    Tab::Fred => self.fred.on_click(pos, shared),
                    Tab::Stocks => self.stocks.on_click(pos, &mut self.symbols, shared),
                    Tab::Fundamentals => self.fundamentals.on_click(pos, &mut self.symbols, shared),
                }
                return self.update_stocks();
            }
            _ => return,
        };
        match self.tab {
            Tab::Lists => self.lists.on_wheel(pos, delta, shared),
            Tab::Fred => self.fred.on_wheel(pos, delta, shared),
            Tab::Stocks => self.stocks.on_wheel(pos, delta, &mut self.symbols, shared),
            Tab::Fundamentals => self
                .fundamentals
                .on_wheel(pos, delta, &mut self.symbols, shared),
        }
    }
}

// The tests are in a file of their own, as there are many.
#[cfg(test)]
#[path = "app_tests.rs"]
pub mod tests;
