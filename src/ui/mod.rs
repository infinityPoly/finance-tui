//! Drawing. Also records where things are, for mouse hit testing.

pub mod chart;
mod format;
mod fred;
mod fundamentals;
mod plot_panel;
mod stocks;
pub mod widgets;

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::{
    api::alpha_vantage::DAILY_LIMIT,
    app::{App, Hits, Tab},
};

const MIN_WIDTH: u16 = 60;
const MIN_HEIGHT: u16 = 17;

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

    draw_tabs(frame, app, tabs);
    let shared = &mut app.shared;
    let (readout, hint) = match app.tab {
        Tab::Fred => (
            fred::draw(frame, shared, &mut app.fred, body),
            fred::hints(&app.fred),
        ),
        Tab::Stocks => (
            stocks::draw(frame, shared, &mut app.stocks, &mut app.symbols, body),
            stocks::hints(&app.stocks),
        ),
        Tab::Fundamentals => {
            fundamentals::draw(frame, shared, &mut app.fundamentals, &mut app.symbols, body);
            (None, fundamentals::hints(&app.fundamentals))
        }
    };
    frame.render_widget(
        readout.unwrap_or_else(|| Line::from(app.shared.status.as_str())),
        status,
    );
    frame.render_widget(Line::from(hint).dark_gray(), hints);
}

fn draw_tabs(frame: &mut Frame, app: &mut App, area: Rect) {
    let mut x = area.x;
    for (i, tab) in Tab::ALL.into_iter().enumerate() {
        let label = format!(" F{} {} ", i + 1, tab.label());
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
    if app.symbols.has_key() {
        let text = format!(
            "AV {}/{DAILY_LIMIT}",
            app.symbols.usage.count(app.shared.today)
        );
        frame.render_widget(Line::from(text).gray().right_aligned(), area);
    }
}

/// Splits a tab into a search box on top, a side column and a main area.
fn layout(area: Rect) -> [Rect; 3] {
    let [search, body] = Layout::vertical([Constraint::Length(3), Constraint::Min(0)]).areas(area);
    let side_width = (area.width * 3 / 10).clamp(24, 44);
    let [side, main] =
        Layout::horizontal([Constraint::Length(side_width), Constraint::Min(0)]).areas(body);
    [search, side, main]
}
