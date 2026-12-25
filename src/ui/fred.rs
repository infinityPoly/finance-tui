//! Draws the FRED tab.

// ratatui: areas, styled text, and rows of a list.
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Stylize,
    text::{Line, Span},
    widgets::ListItem,
};

use super::{
    layout,
    plot_panel::{color, draw_plot_panel},
    widgets::{ResultRow, draw_list, draw_results, draw_search, marquee, panel},
};
use crate::{
    app::Shared,
    nav::{Focus, item_at},
    plot::Data,
    tabs::fred::Fred,
};

/// The keys to show at the bottom, for the panel with the focus.
pub fn hints(fred: &Fred) -> &'static str {
    match fred.focus {
        Focus::Search => {
            "Enter search · Esc leave search · Ctrl+U clear · F1-F6 tabs · Ctrl+C quit"
        }
        Focus::Results => {
            "q quit · / search · Enter add · Tab panel · 1-5 range · v view · s scale · e csv"
        }
        _ => "/ search · Enter hide · d remove · D clear all · S save list · v view · e csv",
    }
}

/// Returns the values under the mouse, if it is over the overlay plot.
/// The parts are the search box, the results, the plotted series and the plot.
pub fn draw(
    frame: &mut Frame,
    shared: &mut Shared,
    fred: &mut Fred,
    area: Rect,
) -> Option<Line<'static>> {
    let [search, side, main] = layout(area);
    let list_height = (fred.plot.series.len() as u16 + 2).clamp(4, side.height / 2);
    let [results, list] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(list_height)]).areas(side);

    draw_search(
        frame,
        shared,
        search,
        " Search FRED (* = any text) ",
        &fred.search.query,
        fred.focus == Focus::Search,
    );
    let rows = fred.results.iter().map(|s| ResultRow {
        id: &s.id,
        details: format!("{} · {}", s.frequency_short, s.units_short),
        title: &s.title,
    });
    draw_results(
        frame,
        shared,
        results,
        rows,
        &mut fred.results_state,
        fred.focus == Focus::Results,
    );
    draw_plotted(frame, shared, fred, list);
    let hint = "Search for a series and press Enter on a result to plot it";
    let count = fred.plot.series.len();
    let pointed = shared
        .mouse
        .and_then(|pos| item_at(shared.hits.list, pos, &fred.list_state, count, 1))
        .map(|i| fred.plot.series[i].meta.id.clone());
    draw_plot_panel(
        frame,
        shared,
        &mut fred.plot,
        main,
        pointed.as_deref(),
        hint,
    )
}

/// Lists the plotted series in their colours, and says if one is hidden or
/// failed.
fn draw_plotted(frame: &mut Frame, shared: &mut Shared, fred: &mut Fred, area: Rect) {
    let focused = fred.focus == Focus::List;
    let block = panel(" Plotted ", focused);
    shared.hits.list = block.inner(area);
    let width = usize::from(shared.hits.list.width);
    let selected = fred.list_state.selected().filter(|_| focused);
    let (step, active) = (shared.marquee.step, &mut shared.marquee.active);
    let items = fred.plot.series.iter().enumerate().map(|(i, p)| {
        let note = match &p.data {
            Data::Idle | Data::Loading => " loading...",
            Data::Failed => " failed",
            Data::Ready(_) if !p.visible => " hidden",
            Data::Ready(_) if !fred.plot.has_data_in_range(p, shared.today) => " no data",
            Data::Ready(_) => "",
        };
        let dot = if p.visible { "● " } else { "○ " };
        let title = if selected == Some(i) {
            let used = 2 + p.meta.id.len() + note.len() + 2;
            marquee(&p.meta.title, width.saturating_sub(used), step, active)
        } else {
            p.meta.title.clone()
        };
        ListItem::new(Line::from(vec![
            Span::from(dot).fg(color(p)),
            Span::from(p.meta.id.clone()),
            Span::from(note).gray(),
            Span::from(format!("  {title}")).gray(),
        ]))
    });
    draw_list(
        frame,
        area,
        block,
        items.collect(),
        &mut fred.list_state,
        focused,
    );
}
