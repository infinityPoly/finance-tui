//! Draws the Stocks tab.

// ratatui: areas, styled text, and rows of a list.
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Stylize},
    text::{Line, Span},
    widgets::ListItem,
};

use super::{
    layout,
    plot_panel::{color, draw_plot_panel},
    widgets::{draw_list, draw_symbol_search, marquee, panel},
};
use crate::{
    api::Source,
    app::Shared,
    nav::{Focus, item_at},
    plot::Data,
    symbols::Symbols,
    tabs::stocks::{Stocks, last_close},
};

/// The keys to show at the bottom, for the panel with the focus.
pub fn hints(stocks: &Stocks) -> &'static str {
    match stocks.focus {
        Focus::Search => {
            "Enter search · Esc leave search · Ctrl+U clear · F1-F6 tabs · Ctrl+C quit"
        }
        Focus::Results => "q quit · / search · Enter add · w add and save · Tab panel · F1-F6 tabs",
        _ => "Enter plot · a all on/off · w keep · d remove · D clear · S save list · v view",
    }
}

/// Returns the values under the mouse, if it is over the overlay plot.
/// The parts are the search box, the results, the symbols and the plot.
pub fn draw(
    frame: &mut Frame,
    shared: &mut Shared,
    stocks: &mut Stocks,
    symbols: &mut Symbols,
    area: Rect,
) -> Option<Line<'static>> {
    let [search, side, main] = layout(area);
    let [results, list] = Layout::vertical([Constraint::Fill(1), Constraint::Fill(1)]).areas(side);
    draw_symbol_search(frame, shared, symbols, search, results, stocks.focus);
    draw_symbols(frame, shared, stocks, symbols, list);
    let hint = if !symbols.has(Source::Tiingo) {
        Source::Tiingo.setup()
    } else if symbols.entries.is_empty() {
        "Search for a company and press Enter on a result"
    } else {
        "Press Enter on a symbol to load its prices"
    };
    let count = symbols.entries.len();
    let pointed = shared
        .mouse
        .and_then(|pos| item_at(shared.hits.list, pos, &stocks.list_state, count, 1))
        .map(|i| symbols.entries[i].symbol.id.as_str());
    draw_plot_panel(frame, shared, &mut stocks.plot, main, pointed, hint)
}

/// Lists the symbols, with the last price of those that are plotted.
fn draw_symbols(
    frame: &mut Frame,
    shared: &mut Shared,
    stocks: &mut Stocks,
    symbols: &Symbols,
    area: Rect,
) {
    let focused = stocks.focus == Focus::List;
    let block = {
        let closes = stocks.plot.series.iter().filter_map(last_close);
        let title = match closes.map(|close| close.date).max() {
            Some(date) => format!(" Symbols · {date} "),
            None => " Symbols ".into(),
        };
        panel(title, focused)
    };
    shared.hits.list = block.inner(area);
    let width = usize::from(shared.hits.list.width);
    let selected = stocks.list_state.selected().filter(|_| focused);
    let (step, active) = (shared.marquee.step, &mut shared.marquee.active);
    let items = symbols.entries.iter().enumerate().map(|(i, entry)| {
        let id = &entry.symbol.id;
        let star = if entry.saved { "★ " } else { "  " };
        let plotted = stocks.plot.get(id);
        let dot = match plotted {
            Some(p) if p.visible => Span::from("● ").fg(color(p)),
            Some(p) => Span::from("○ ").fg(color(p)),
            None => Span::from("  "),
        };
        let note = match plotted.map(|p| &p.data) {
            Some(Data::Idle) => " not loaded",
            Some(Data::Loading) => " loading...",
            Some(Data::Failed) => " failed",
            _ => "",
        };
        let quote = plotted.and_then(last_close).map(|close| {
            let text = format!(" {:.2} {:+.2}%", close.price, close.change_percent);
            (text, close)
        });
        let quote_width = quote.as_ref().map_or(0, |(text, _)| text.len());
        let used = 4 + id.len() + quote_width + note.len() + 2;
        let name = if selected == Some(i) {
            marquee(&entry.symbol.name, width.saturating_sub(used), step, active)
        } else {
            entry.symbol.name.clone()
        };
        let mut spans = vec![Span::from(star).yellow(), dot, Span::from(id.clone())];
        if let Some((text, close)) = quote {
            let color = if close.change_percent < 0.0 {
                Color::LightRed
            } else {
                Color::LightGreen
            };
            spans.push(Span::from(text).fg(color));
        }
        spans.push(Span::from(note).gray());
        spans.push(Span::from(format!("  {name}")).gray());
        ListItem::new(Line::from(spans))
    });
    draw_list(
        frame,
        area,
        block,
        items.collect(),
        &mut stocks.list_state,
        focused,
    );
}
