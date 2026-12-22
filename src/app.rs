//! The app as a whole: tabs, shared state, and passing input to the open tab.

use std::{
    path::PathBuf,
    sync::mpsc::Sender,
    time::{Duration, Instant},
};

use chrono::NaiveDate;
use ratatui::{
    crossterm::event::{
        KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    },
    layout::{Position, Rect},
};
use serde::{Deserialize, Serialize};

use crate::{
    api::{Response, fred},
    nav::Focus,
    plot::Action,
    store::{reports::ReportStore, session::Session},
    symbols::{Senders, Symbols},
    tabs::{fred::Fred, fundamentals::Fundamentals, stocks::Stocks},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Tab {
    #[default]
    Fred,
    Stocks,
    Fundamentals,
}

impl Tab {
    pub const ALL: [Tab; 3] = [Tab::Fred, Tab::Stocks, Tab::Fundamentals];

    pub fn label(self) -> &'static str {
        match self {
            Tab::Fred => "FRED",
            Tab::Stocks => "Stocks",
            Tab::Fundamentals => "Fundamentals",
        }
    }

    fn step(self, delta: isize) -> Self {
        Self::ALL[(self as isize + delta).rem_euclid(3) as usize]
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

const MARQUEE_STEP: Duration = Duration::from_millis(150);

/// Where things were last drawn, for mouse hit testing.
#[derive(Default)]
pub struct Hits {
    pub tabs: Vec<(Rect, Tab)>,
    pub search: Rect,
    pub results: Rect,
    pub list: Rect,
    pub table: Rect,
    pub plot: Rect,
    pub buttons: Vec<(Rect, Action)>,
}

impl Hits {
    pub fn button_at(&self, pos: Position) -> Option<Action> {
        self.buttons
            .iter()
            .find(|(rect, _)| rect.contains(pos))
            .map(|(_, action)| *action)
    }
}

/// State that every tab uses.
pub struct Shared {
    pub today: NaiveDate,
    pub status: String,
    pub mouse: Option<Position>,
    pub hits: Hits,
    pub marquee: Marquee,
}

pub struct App {
    pub tab: Tab,
    pub shared: Shared,
    pub fred: Fred,
    pub symbols: Symbols,
    pub stocks: Stocks,
    pub fundamentals: Fundamentals,
    pub quit: bool,
}

pub struct Setup {
    pub fred: Sender<fred::Request>,
    pub stocks: Senders,
    pub today: NaiveDate,
    pub session: Option<Session>,
    pub reports_dir: PathBuf,
}

impl App {
    pub fn new(setup: Setup) -> Self {
        let mut app = Self {
            tab: Tab::Fred,
            shared: Shared {
                today: setup.today,
                status: "Type a search and press Enter".into(),
                mouse: None,
                hits: Hits::default(),
                marquee: Marquee {
                    step: 0,
                    active: false,
                    row: None,
                    since: Instant::now(),
                },
            },
            fred: Fred::new(setup.fred),
            symbols: Symbols::new(setup.stocks, ReportStore::new(setup.reports_dir)),
            stocks: Stocks::default(),
            fundamentals: Fundamentals::default(),
            quit: false,
        };
        if let Some(session) = setup.session {
            app.tab = session.tab;
            app.fred.restore(&session, &mut app.shared);
            app.symbols.restore(session.symbols);
            app.fundamentals.restore(session.compared, &app.symbols);
            if let Some(stocks) = session.stocks {
                app.stocks.restore(stocks, &app.symbols);
            }
        }
        app.update_stocks();
        app
    }

    pub fn session(&self) -> Session {
        Session {
            series: self.fred.saved_series(),
            range: self.fred.plot.selected_range,
            scaling: self.fred.plot.scaling,
            view: self.fred.plot.view,
            tab: self.tab,
            symbols: self.symbols.saved(),
            stocks: Some(self.stocks.session(&self.symbols)),
            compared: self.fundamentals.compared_and_saved(&self.symbols),
        }
    }

    pub fn focus(&self) -> Focus {
        match self.tab {
            Tab::Fred => self.fred.focus,
            Tab::Stocks => self.stocks.focus,
            Tab::Fundamentals => self.fundamentals.focus,
        }
    }

    /// Advances the scrolling text, restarting it when the selection changes.
    /// Returns whether the screen needs redrawing.
    pub fn tick(&mut self, now: Instant) -> bool {
        let selected = match self.tab {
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

    pub fn on_fred(&mut self, response: fred::Response) {
        self.fred.on_response(response, &mut self.shared);
    }

    pub fn on_stock_data(&mut self, response: Response) {
        let dropped = self.symbols.on_answer(&response, &mut self.shared);
        for response in std::iter::once(response).chain(dropped) {
            self.on_answer(response);
        }
        self.update_stocks();
    }

    fn update_stocks(&mut self) {
        if self.tab == Tab::Stocks {
            self.stocks.update(&mut self.symbols, &mut self.shared);
        }
    }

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

    pub fn on_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        if control && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        if self.tab == Tab::Fundamentals && self.fundamentals.is_confirming() {
            self.fundamentals
                .on_confirm_key(key.code, &mut self.symbols, &mut self.shared);
            return;
        }
        match key.code {
            KeyCode::F(n @ 1..=3) => return self.open_tab(Tab::ALL[usize::from(n) - 1]),
            _ if self.focus() == Focus::Search => {}
            _ if control => return,
            KeyCode::Char('q') => {
                self.quit = true;
                return;
            }
            KeyCode::Char('[') => return self.open_tab(self.tab.step(-1)),
            KeyCode::Char(']') => return self.open_tab(self.tab.step(1)),
            _ => {}
        }
        let shared = &mut self.shared;
        match self.tab {
            Tab::Fred => self.fred.on_key(key, shared),
            Tab::Stocks => self.stocks.on_key(key, &mut self.symbols, shared),
            Tab::Fundamentals => self.fundamentals.on_key(key, &mut self.symbols, shared),
        }
        self.update_stocks();
    }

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

    pub fn on_mouse(&mut self, mouse: MouseEvent) {
        let pos = Position::new(mouse.column, mouse.row);
        self.shared.mouse = Some(pos);
        if self.tab == Tab::Fundamentals && self.fundamentals.is_confirming() {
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
                    Tab::Fred => self.fred.on_click(pos, shared),
                    Tab::Stocks => self.stocks.on_click(pos, &mut self.symbols, shared),
                    Tab::Fundamentals => self.fundamentals.on_click(pos, &mut self.symbols, shared),
                }
                return self.update_stocks();
            }
            _ => return,
        };
        match self.tab {
            Tab::Fred => self.fred.on_wheel(pos, delta, shared),
            Tab::Stocks => self.stocks.on_wheel(pos, delta, &mut self.symbols, shared),
            Tab::Fundamentals => self
                .fundamentals
                .on_wheel(pos, delta, &mut self.symbols, shared),
        }
    }
}

#[cfg(test)]
#[path = "app_tests.rs"]
pub mod tests;
