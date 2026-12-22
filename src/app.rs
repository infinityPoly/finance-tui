//! Application state and input handling.

use std::{path::Path, sync::mpsc::Sender, time::{Duration, Instant}};

use chrono::NaiveDate;
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind},
    layout::{Position, Rect},
    widgets::ListState,
};
use serde::{Deserialize, Serialize};

use crate::{
    fred::{Request, Response, SeriesMeta},
    series::{Point, Range, Scaling},
    storage::{SavedSeries, Session, export_csv},
};

/// Terminal rows per search result.
pub const RESULT_HEIGHT: u16 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Search,
    Results,
    Plotted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum View {
    Overlay,
    Separate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    SetRange(Range),
    SetView(View),
    CycleScaling,
}

pub enum Data {
    Loading,
    Ready(Vec<Point>),
    Failed,
}

pub struct Plotted {
    pub meta: SeriesMeta,
    pub data: Data,
    pub visible: bool,
    /// Index into the palette; fixed for as long as the series is plotted.
    pub color: usize,
}

impl Plotted {
    pub fn points(&self) -> &[Point] {
        match &self.data {
            Data::Ready(points) => points,
            _ => &[],
        }
    }
}

/// Scrolls the selected row's text when it is too long to fit.
pub struct Marquee {
    /// Characters scrolled so far.
    pub step: usize,
    /// Set by drawing: whether the selected row has text that does not fit.
    pub active: bool,
    row: Option<(Focus, String)>,
    since: Instant,
}

const MARQUEE_STEP: Duration = Duration::from_millis(150);

/// Where things were last drawn, for mouse hit testing.
#[derive(Default)]
pub struct Hits {
    pub search: Rect,
    pub results: Rect,
    pub plotted: Rect,
    pub plot: Rect,
    pub buttons: Vec<(Rect, Action)>,
}

pub struct App {
    pub today: NaiveDate,
    pub focus: Focus,
    pub query: String,
    pub results: Vec<SeriesMeta>,
    pub results_state: ListState,
    pub plotted: Vec<Plotted>,
    pub plotted_state: ListState,
    pub range: Range,
    pub scaling: Scaling,
    pub view: View,
    /// First chart shown in the separate view. Drawing clamps it.
    pub chart_scroll: usize,
    pub mouse: Option<Position>,
    pub status: String,
    pub hits: Hits,
    pub marquee: Marquee,
    pub quit: bool,
    search_id: u64,
    requests: Sender<Request>,
}

impl App {
    pub fn new(requests: Sender<Request>, today: NaiveDate, session: Option<Session>) -> Self {
        let mut app = Self {
            today,
            focus: Focus::Search,
            query: String::new(),
            results: Vec::new(),
            results_state: ListState::default(),
            plotted: Vec::new(),
            plotted_state: ListState::default(),
            range: Range::Y10,
            scaling: Scaling::Auto,
            view: View::Overlay,
            chart_scroll: 0,
            mouse: None,
            status: "Type a search and press Enter".into(),
            hits: Hits::default(),
            marquee: Marquee { step: 0, active: false, row: None, since: Instant::now() },
            quit: false,
            search_id: 0,
            requests,
        };
        if let Some(session) = session {
            app.range = session.range;
            app.scaling = session.scaling;
            app.view = session.view;
            for saved in session.series {
                app.add(saved.meta, saved.visible);
            }
        }
        app
    }

    pub fn session(&self) -> Session {
        Session {
            series: self
                .plotted
                .iter()
                .map(|p| SavedSeries { meta: p.meta.clone(), visible: p.visible })
                .collect(),
            range: self.range,
            scaling: self.scaling,
            view: self.view,
        }
    }

    /// Advances the scrolling text, restarting it when the selection changes.
    /// Returns whether the screen needs redrawing.
    pub fn tick(&mut self, now: Instant) -> bool {
        let selected = match self.focus {
            Focus::Search => None,
            Focus::Results => self.results_state.selected().and_then(|i| self.results.get(i)),
            Focus::Plotted => self.plotted_state.selected().and_then(|i| self.plotted.get(i)).map(|p| &p.meta),
        };
        let row = selected.map(|meta| (self.focus, meta.id.clone()));
        if row != self.marquee.row {
            self.marquee.row = row;
            self.marquee.since = now;
        }
        let elapsed = now.saturating_duration_since(self.marquee.since);
        let step = (elapsed.as_millis() / MARQUEE_STEP.as_millis()) as usize;
        let changed = step != self.marquee.step;
        self.marquee.step = step;
        changed && self.marquee.active
    }

    fn send(&mut self, request: Request) {
        if self.requests.send(request).is_err() {
            self.status = "The download thread has stopped; please restart".into();
        }
    }

    fn add(&mut self, meta: SeriesMeta, visible: bool) {
        let color = (0..).find(|c| self.plotted.iter().all(|p| p.color != *c)).unwrap_or(0);
        self.send(Request::Load { series_id: meta.id.clone() });
        self.plotted.push(Plotted { meta, data: Data::Loading, visible, color });
        if self.plotted_state.selected().is_none() {
            self.plotted_state.select(Some(0));
        }
    }

    pub fn on_response(&mut self, response: Response) {
        match response {
            Response::Search { id, .. } if id != self.search_id => {}
            Response::Search { result: Ok(results), .. } => {
                self.status = match results.len() {
                    0 => format!("No series found for \"{}\"", self.query),
                    n => format!("{n} results. Enter or click adds one to the plot"),
                };
                self.results_state = ListState::default();
                if !results.is_empty() {
                    self.results_state.select(Some(0));
                }
                self.results = results;
            }
            Response::Search { result: Err(error), .. } => self.status = format!("Search failed: {error}"),
            Response::Load { series_id, result } => {
                let Some(p) = self.plotted.iter_mut().find(|p| p.meta.id == series_id) else {
                    return; // removed while loading
                };
                match result {
                    Ok(points) => {
                        self.status = format!("Loaded {series_id} ({} observations)", points.len());
                        p.data = Data::Ready(points);
                    }
                    Err(error) => {
                        self.status = format!("{series_id}: {error}. Press Enter on it to retry");
                        p.data = Data::Failed;
                    }
                }
            }
        }
    }

    pub fn on_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('c') => self.quit = true,
                KeyCode::Char('u') if self.focus == Focus::Search => self.query.clear(),
                _ => {}
            }
            return;
        }
        if self.focus == Focus::Search {
            match key.code {
                KeyCode::Enter => self.search(),
                KeyCode::Esc | KeyCode::Tab | KeyCode::Down => self.focus = Focus::Results,
                KeyCode::BackTab => self.focus = Focus::Plotted,
                KeyCode::Backspace => {
                    self.query.pop();
                }
                KeyCode::Char(c) => self.query.push(c),
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('/') => self.focus = Focus::Search,
            KeyCode::Tab => {
                self.focus = if self.focus == Focus::Results { Focus::Plotted } else { Focus::Search }
            }
            KeyCode::BackTab => {
                self.focus = if self.focus == Focus::Results { Focus::Search } else { Focus::Results }
            }
            KeyCode::Up | KeyCode::Char('k') => self.move_selection(self.focus, -1),
            KeyCode::Down | KeyCode::Char('j') => self.move_selection(self.focus, 1),
            KeyCode::Enter => self.activate(),
            KeyCode::Char('d') if self.focus == Focus::Plotted => self.remove_selected(),
            KeyCode::Char(c @ '1'..='5') => self.apply(Action::SetRange(Range::ALL[c as usize - '1' as usize])),
            KeyCode::Char('v') => self.apply(Action::SetView(match self.view {
                View::Overlay => View::Separate,
                View::Separate => View::Overlay,
            })),
            KeyCode::PageUp => self.scroll_charts(-1),
            KeyCode::PageDown => self.scroll_charts(1),
            KeyCode::Char('s') => self.apply(Action::CycleScaling),
            KeyCode::Char('e') => self.export(),
            _ => {}
        }
    }

    pub fn on_mouse(&mut self, mouse: MouseEvent) {
        let pos = Position::new(mouse.column, mouse.row);
        self.mouse = Some(pos);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => self.click(pos),
            MouseEventKind::ScrollUp => self.wheel(pos, -1),
            MouseEventKind::ScrollDown => self.wheel(pos, 1),
            _ => {}
        }
    }

    fn click(&mut self, pos: Position) {
        if let Some(&(_, action)) = self.hits.buttons.iter().find(|(rect, _)| rect.contains(pos)) {
            self.apply(action);
        } else if self.hits.search.contains(pos) {
            self.focus = Focus::Search;
        } else if self.hits.results.contains(pos) {
            self.focus = Focus::Results;
            let row = (pos.y - self.hits.results.y) / RESULT_HEIGHT;
            // A list only draws items that fit whole.
            if row < self.hits.results.height / RESULT_HEIGHT {
                self.click_row(self.focus, usize::from(row));
            }
        } else if self.hits.plotted.contains(pos) {
            self.focus = Focus::Plotted;
            self.click_row(self.focus, usize::from(pos.y - self.hits.plotted.y));
        }
    }

    fn click_row(&mut self, list: Focus, row: usize) {
        let (state, len) = self.list(list);
        let index = state.offset() + row;
        if index < len {
            state.select(Some(index));
            self.activate();
        }
    }

    fn wheel(&mut self, pos: Position, delta: isize) {
        if self.hits.results.contains(pos) {
            self.move_selection(Focus::Results, delta);
        } else if self.hits.plotted.contains(pos) {
            self.move_selection(Focus::Plotted, delta);
        } else if self.hits.plot.contains(pos) {
            self.scroll_charts(delta);
        }
    }

    fn list(&mut self, list: Focus) -> (&mut ListState, usize) {
        match list {
            Focus::Plotted => (&mut self.plotted_state, self.plotted.len()),
            _ => (&mut self.results_state, self.results.len()),
        }
    }

    fn move_selection(&mut self, list: Focus, delta: isize) {
        let (state, len) = self.list(list);
        if len > 0 {
            let current = state.selected().unwrap_or(0);
            state.select(Some(current.saturating_add_signed(delta).min(len - 1)));
        }
    }

    fn scroll_charts(&mut self, delta: isize) {
        if self.view == View::Separate {
            self.chart_scroll = self.chart_scroll.saturating_add_signed(delta);
        }
    }

    fn search(&mut self) {
        let text = self.query.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.search_id += 1;
        self.status = format!("Searching for \"{text}\"...");
        self.focus = Focus::Results;
        self.send(Request::Search { id: self.search_id, text });
    }

    fn activate(&mut self) {
        match self.focus {
            Focus::Search => {}
            Focus::Results => {
                let Some(meta) = self.results_state.selected().and_then(|i| self.results.get(i)) else {
                    return;
                };
                let meta = meta.clone();
                if let Some(p) = self.plotted.iter_mut().find(|p| p.meta.id == meta.id) {
                    p.visible = true;
                    self.status = format!("{} is already plotted", meta.id);
                } else {
                    self.status = format!("Loading {}...", meta.id);
                    self.add(meta, true);
                }
            }
            Focus::Plotted => {
                let Some(p) = self.plotted_state.selected().and_then(|i| self.plotted.get_mut(i)) else {
                    return;
                };
                if matches!(p.data, Data::Failed) {
                    p.data = Data::Loading;
                    let series_id = p.meta.id.clone();
                    self.status = format!("Loading {series_id}...");
                    self.send(Request::Load { series_id });
                } else {
                    p.visible = !p.visible;
                }
            }
        }
    }

    fn remove_selected(&mut self) {
        let Some(index) = self.plotted_state.selected().filter(|i| *i < self.plotted.len()) else {
            return;
        };
        let removed = self.plotted.remove(index);
        self.status = format!("Removed {}", removed.meta.id);
        let last = self.plotted.len().checked_sub(1);
        self.plotted_state.select(last.map(|last| index.min(last)));
    }

    fn apply(&mut self, action: Action) {
        match action {
            Action::SetRange(range) => self.range = range,
            Action::SetView(view) => self.view = view,
            Action::CycleScaling if self.view == View::Separate => {
                self.status = "Scaling applies to the overlay view; separate charts show real values".into();
            }
            Action::CycleScaling => self.scaling = self.scaling.next(),
        }
    }

    fn export(&mut self) {
        let series: Vec<_> = self
            .plotted
            .iter()
            .filter(|p| p.visible)
            .map(|p| (&p.meta, self.range.slice(p.points(), self.today)))
            .filter(|(_, points)| !points.is_empty())
            .collect();
        if series.is_empty() {
            self.status = "Nothing to export: no visible data in this range".into();
            return;
        }
        let timestamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        self.status = match export_csv(Path::new("exports"), &timestamp, &series) {
            Ok(path) => format!("Exported {} series to {}", series.len(), path.display()),
            Err(error) => format!("Export failed: {error:#}"),
        };
    }
}

#[cfg(test)]
pub mod tests {
    use std::sync::mpsc::{Receiver, channel};

    use super::*;

    pub fn meta(id: &str, units: &str) -> SeriesMeta {
        SeriesMeta {
            id: id.into(),
            title: format!("{id} title"),
            units: units.into(),
            units_short: units.into(),
            frequency_short: "M".into(),
        }
    }

    /// An app with loaded yearly series: (id, units, values from 2020 on).
    pub fn app_with(series: &[(&str, &str, &[f64])]) -> (App, Receiver<Request>) {
        let (tx, rx) = channel();
        let mut app = App::new(tx, "2024-06-01".parse().unwrap(), None);
        for (id, units, values) in series {
            app.add(meta(id, units), true);
            let points = values
                .iter()
                .zip(2020..)
                .map(|(&value, year)| Point { date: NaiveDate::from_ymd_opt(year, 1, 1).unwrap(), value })
                .collect();
            app.on_response(Response::Load { series_id: id.to_string(), result: Ok(points) });
        }
        (app, rx)
    }

    fn press(app: &mut App, code: KeyCode) {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    #[test]
    fn shortcuts_are_text_while_searching() {
        let (mut app, _rx) = app_with(&[]);
        for c in "q1sv".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        assert_eq!(app.query, "q1sv");
        assert!(!app.quit);
        assert_eq!(app.range, Range::Y10);
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Char('1'));
        assert_eq!(app.range, Range::Y1);
        press(&mut app, KeyCode::Char('q'));
        assert!(app.quit);
    }

    #[test]
    fn stale_search_results_are_ignored() {
        let (mut app, _rx) = app_with(&[]);
        app.query = "a".into();
        app.search();
        app.search();
        app.on_response(Response::Search { id: 1, result: Ok(vec![meta("OLD", "%")]) });
        assert!(app.results.is_empty());
        app.on_response(Response::Search { id: 2, result: Ok(vec![meta("NEW", "%")]) });
        assert_eq!(app.results[0].id, "NEW");
        // Adding it twice plots it once.
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.plotted.len(), 1);
    }

    #[test]
    fn marquee_restarts_on_a_new_selection() {
        let (mut app, _rx) = app_with(&[("A", "%", &[1.0]), ("B", "%", &[1.0])]);
        app.focus = Focus::Plotted;
        app.marquee.active = true;
        let start = Instant::now();
        app.tick(start);
        assert!(app.tick(start + MARQUEE_STEP * 7));
        assert_eq!(app.marquee.step, 7);
        press(&mut app, KeyCode::Down);
        app.tick(start + MARQUEE_STEP * 8);
        assert_eq!(app.marquee.step, 0);
        app.marquee.active = false; // everything fits: no needless redraws
        assert!(!app.tick(start + MARQUEE_STEP * 20));
    }

    #[test]
    fn failed_load_can_be_retried() {
        let (mut app, rx) = app_with(&[("A", "%", &[1.0])]);
        app.on_response(Response::Load { series_id: "A".into(), result: Err("offline".into()) });
        assert!(app.status.contains("offline"));
        while rx.try_recv().is_ok() {}
        app.focus = Focus::Plotted;
        press(&mut app, KeyCode::Enter);
        assert!(matches!(rx.try_recv(), Ok(Request::Load { series_id }) if series_id == "A"));
    }

    #[test]
    fn removing_reuses_the_color_and_keeps_a_valid_selection() {
        let (mut app, _rx) = app_with(&[("A", "%", &[1.0]), ("B", "%", &[1.0])]);
        app.focus = Focus::Plotted;
        press(&mut app, KeyCode::Char('d'));
        assert_eq!(app.plotted[0].meta.id, "B");
        assert_eq!(app.plotted[0].color, 1);
        app.add(meta("C", "%"), true);
        assert_eq!(app.plotted[1].color, 0);
        press(&mut app, KeyCode::Char('d'));
        press(&mut app, KeyCode::Char('d'));
        press(&mut app, KeyCode::Char('d'));
        assert!(app.plotted.is_empty());
        assert_eq!(app.plotted_state.selected(), None);
    }
}
