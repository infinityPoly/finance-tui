//! Draws a table of holdings, for the ETFs and 13F tabs.

// ratatui: `List` draws rows and marks the selected one.
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Margin, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{List, ListItem, ListState, Scrollbar, ScrollbarOrientation, ScrollbarState},
};

use super::{
    format::format_compact,
    widgets::{marquee, selection_style},
};
use crate::{
    app::Shared,
    holdings::{Holdings, symbol_in},
    report::{Table, number},
    symbols::Symbols,
};

/// The narrowest that the names may get. Columns that do not fit are left out.
const NAME_WIDTH: usize = 20;

/// A column after the name.
pub struct Column {
    pub title: &'static str,
    /// The name of the column in the table.
    pub field: &'static str,
    pub width: usize,
}

/// What to show in a table of holdings.
pub struct Contents<'a> {
    pub table: &'a Table,
    pub columns: &'a [Column],
    /// To mark the holdings that are in the list of symbols.
    pub symbols: &'a Symbols,
}

/// Draws the rows that match the filter, with a dot at those that are in
/// Symbols. Only makes those in view, as a table can have over ten thousand.
pub fn draw_holdings(
    frame: &mut Frame,
    shared: &mut Shared,
    holdings: &mut Holdings,
    contents: Contents,
    focused: bool,
    area: Rect,
) {
    let Contents {
        table,
        columns,
        symbols,
    } = contents;
    let rows = holdings.rows(table);
    let filter = &holdings.filter.query;
    let filter_height = u16::from(holdings.typing || !filter.is_empty());
    let [filter_area, header, body] = Layout::vertical([
        Constraint::Length(filter_height),
        Constraint::Length(1),
        Constraint::Min(0),
    ])
    .areas(area);
    let cursor = if holdings.typing { "█" } else { "" };
    let line = Line::from(vec![
        Span::from(format!("Filter: {filter}{cursor}")).yellow(),
        Span::from(format!(
            "  {} of {} · Esc shows all",
            rows.len(),
            table.rows.len()
        ))
        .gray(),
    ]);
    frame.render_widget(line, filter_area);

    // The first columns are the most important. One cell is for the scrollbar,
    // and two are for the dot.
    let width = usize::from(area.width).saturating_sub(3);
    let mut name_width = width;
    let mut shown = Vec::new();
    for column in columns {
        let Some(index) = table.columns.iter().position(|c| c == column.field) else {
            continue;
        };
        if name_width > NAME_WIDTH + column.width {
            name_width -= column.width + 1;
            shown.push((column, index));
        }
    }
    let mut title = format!("  {:name_width$}", "Name");
    for (column, _) in &shown {
        title += &format!(" {:>1$}", column.title, column.width);
    }
    frame.render_widget(Line::from(title).cyan(), header);
    shared.hits.table = body;

    let height = usize::from(body.height);
    let last_offset = rows.len().saturating_sub(height);
    let state = &mut holdings.state;
    let selected = state
        .selected()
        .unwrap_or(0)
        .min(rows.len().saturating_sub(1));
    state.select((!rows.is_empty()).then_some(selected));
    // Scroll just far enough for the selection to be in view.
    let lowest = (selected + 1).saturating_sub(height);
    let offset = state.offset().max(lowest).min(selected).min(last_offset);
    *state.offset_mut() = offset;

    let (step, active) = (shared.marquee.step, &mut shared.marquee.active);
    let items = rows
        .iter()
        .enumerate()
        .skip(offset)
        .take(height)
        .map(|(i, &row)| {
            let listed = symbol_in(table, row)
                .is_some_and(|symbol| symbols.entries.iter().any(|e| e.symbol.id == symbol.id));
            let row = &table.rows[row];
            let name = if focused && i == selected {
                marquee(&row[0], name_width, step, active)
            } else {
                row[0].chars().take(name_width).collect()
            };
            let mut spans = vec![
                Span::from(if listed { "● " } else { "  " }).cyan(),
                Span::from(format!("{name:name_width$}")),
            ];
            for (column, index) in &shown {
                let text = cell(column.field, &row[*index]);
                let text: String = text.chars().take(column.width).collect();
                let color = color(column.field, &row[*index]);
                let width = column.width;
                spans.push(Span::from(format!(" {text:>width$}")).fg(color));
            }
            ListItem::new(Line::from(spans))
        });
    // The list only has the rows in view, so it needs a state of its own.
    let mut in_view = ListState::default().with_selected(Some(selected - offset));
    let list = List::new(items).highlight_style(selection_style(focused));
    frame.render_stateful_widget(list, body, &mut in_view);
    if last_offset > 0 {
        let mut position = ScrollbarState::new(last_offset + 1)
            .position(offset)
            .viewport_content_length(height);
        let bar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .style(Style::new().fg(if focused { Color::Cyan } else { Color::Gray }));
        frame.render_stateful_widget(bar, body.inner(Margin::new(0, 0)), &mut position);
    }
}

/// The text of a cell: amounts are shortened, and changes have a sign.
fn cell(field: &str, text: &str) -> String {
    match (field, number(text)) {
        ("percent", Some(value)) => format!("{value:.2}"),
        ("change", Some(0.0)) => "–".into(),
        ("change", Some(value)) if value.abs() >= 1000.0 => {
            format!("{}%", format_compact(value.round()))
        }
        ("change", Some(value)) => format!("{value:+.1}%"),
        ("value" | "shares", Some(value)) => format_compact(value),
        _ => text.into(),
    }
}

/// Green for what a firm bought and red for what it sold.
fn color(field: &str, text: &str) -> Color {
    match (field, text, number(text)) {
        ("change", "new", _) => Color::LightGreen,
        ("change", "sold", _) => Color::LightRed,
        ("change", _, Some(value)) if value > 0.0 => Color::LightGreen,
        ("change", _, Some(value)) if value < 0.0 => Color::LightRed,
        _ => Color::Reset,
    }
}
