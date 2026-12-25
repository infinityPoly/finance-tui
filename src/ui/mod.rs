//! Drawing. Also records where things are, for mouse hit testing.

pub mod chart;
pub mod etfs;
pub mod firms;
pub mod format;
mod fred;
pub mod fundamentals;
mod holdings;
pub mod lists;
mod plot_panel;
mod stocks;
mod terms;
mod valuation;
pub mod widgets;

// ratatui: a `Frame` is the screen being drawn. A `Layout` divides an area by
// `Constraint`s, widgets such as `Paragraph` go into the parts, and a `Line` is
// made of `Span`s, which are pieces of text with a style.
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::{
    app::{App, Hits, Tab},
    tabs::lists::Current,
};

/// The narrowest terminal in which everything still fits.
const MIN_WIDTH: u16 = 60;
/// The lowest one.
const MIN_HEIGHT: u16 = 17;

/// Draws the whole screen: the tab bar, the open tab, the status line and the
/// key hints. ratatui then sends only what changed to the terminal.
pub fn draw(frame: &mut Frame, app: &mut App) {
    app.shared.hits = Hits::default();
    app.shared.marquee.active = false;
    let area = frame.area();
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        let text = format!("Please enlarge the terminal to at least {MIN_WIDTH}x{MIN_HEIGHT}");
        frame.render_widget(Paragraph::new(text), area);
        return;
    }
    let [tabs, body, status, hints] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);

    let current = app.current();
    draw_tabs(frame, app, &current, tabs);
    let shared = &mut app.shared;
    let (readout, hint) = match app.tab {
        Tab::Lists => {
            lists::draw(frame, shared, &mut app.lists, &current, body);
            (None, lists::HINTS)
        }
        Tab::Fred => (
            fred::draw(frame, shared, &mut app.fred, body),
            fred::hints(&app.fred),
        ),
        Tab::Stocks => (
            stocks::draw(frame, shared, &mut app.stocks, &mut app.symbols, body),
            stocks::hints(&app.stocks),
        ),
        Tab::Fundamentals => (
            fundamentals::draw(frame, shared, &mut app.fundamentals, &mut app.symbols, body),
            fundamentals::hints(&app.fundamentals),
        ),
        Tab::Etfs => {
            etfs::draw(frame, shared, &mut app.etfs, &mut app.symbols, body);
            (None, etfs::hints(&app.etfs))
        }
        Tab::Firms => {
            firms::draw(frame, shared, &mut app.firms, &app.symbols, body);
            (None, firms::hints(&app.firms))
        }
    };
    let question = app.lists.question();
    let question = question.or_else(|| app.stocks.question(&app.symbols));
    let question = question.map(|text| Line::from(text).yellow());
    let readout = question.or(readout);
    frame.render_widget(
        readout.unwrap_or_else(|| Line::from(app.shared.status.as_str())),
        status,
    );
    frame.render_widget(Line::from(hint).dark_gray(), hints);
    if let Some(form) = &app.lists.form {
        lists::draw_form(frame, &app.lists, form);
    }
}

/// Draws the tab bar, and notes where each tab is for the mouse.
fn draw_tabs(frame: &mut Frame, app: &mut App, current: &Current, area: Rect) {
    let mut x = area.x;
    // In a narrow terminal, leave out the blanks around the names.
    let labels = Tab::ALL.map(|tab| tab.label().len() + 6);
    let is_narrow = labels.iter().sum::<usize>() > usize::from(area.width);
    for (i, tab) in Tab::ALL.into_iter().enumerate() {
        let label = format!("F{} {}", i + 1, tab.label());
        let label = if is_narrow {
            label
        } else {
            format!(" {label} ")
        };
        let rect = Rect::new(x, area.y, label.len() as u16, 1);
        let style = if tab == app.tab {
            Style::new().fg(Color::Black).bg(Color::Cyan)
        } else {
            Style::new().fg(Color::Gray)
        };
        frame.render_widget(Span::styled(label, style), rect);
        app.shared.hits.tabs.push((rect, tab));
        x = rect.right() + 1;
    }
    // On the right, the list this tab shows.
    let Some(list) = app.kind().and_then(|kind| app.lists.loaded(kind)) else {
        return;
    };
    let mut text = format!("List: {}", list.name);
    if !list.has_same_items(current.of(list.kind())) {
        text += " (changed)";
    }
    let width = Line::from(text.as_str()).width() as u16;
    if x + width <= area.right() {
        let rect = Rect::new(area.right() - width, area.y, width, 1);
        frame.render_widget(Line::from(text).gray(), rect);
    }
}

/// Width of the column on the left of every tab.
fn side_width(area: Rect) -> u16 {
    (area.width * 3 / 10).clamp(24, 44)
}

/// Splits a tab into a search box on top, a side column and a main area.
fn layout(area: Rect) -> [Rect; 3] {
    let [search, body] = Layout::vertical([Constraint::Length(3), Constraint::Min(0)]).areas(area);
    let [side, main] =
        Layout::horizontal([Constraint::Length(side_width(area)), Constraint::Min(0)]).areas(body);
    [search, side, main]
}
