//! The help of the Fundamentals tab: what the terms on the screen mean.

// ratatui: a `ListItem` may have several lines, here a term and its
// explanation.
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Stylize,
    text::{Line, Text},
    widgets::{List, ListItem, Paragraph},
};

use super::{
    format::{humanize, wrap},
    widgets::{panel, selection_style},
};
use crate::{
    nav::Focus,
    symbols::Symbols,
    tabs::fundamentals::Fundamentals,
    terms::{about, explain},
};

/// Lists the terms of the open report. The selection is that of its table.
pub fn draw_terms(frame: &mut Frame, tab: &mut Fundamentals, symbols: &Symbols, area: Rect) {
    let Some((_, kind)) = tab.open else {
        return;
    };
    let fields = tab.fields(symbols);
    let selected = tab.table_state.selected();
    let Some(state) = &mut tab.help else {
        return;
    };
    let focused = tab.focus == Focus::Table;
    let block = panel(format!(" {} explained ", kind.label()), focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let width = usize::from(inner.width);
    let mut intro = wrap(about(kind), width);
    intro.push(String::new());
    if inner.height < 15 {
        intro.clear(); // the terms need the room
    }
    let [top, body] =
        Layout::vertical([Constraint::Length(intro.len() as u16), Constraint::Min(0)]).areas(inner);
    let intro: Vec<Line> = intro.into_iter().map(Line::from).collect();
    frame.render_widget(Paragraph::new(intro), top);

    let items = fields.iter().enumerate().map(|(i, field)| {
        let term = Line::from(humanize(field)).cyan();
        let mut lines = vec![if selected == Some(i) {
            term.style(selection_style(focused))
        } else {
            term
        }];
        let text = explain(field).unwrap_or("No explanation yet.");
        let text = wrap(text, width.saturating_sub(2));
        lines.extend(text.into_iter().map(|line| Line::from(format!("  {line}"))));
        ListItem::new(Text::from(lines))
    });
    state.select(selected);
    frame.render_stateful_widget(List::new(items), body, state);
}
