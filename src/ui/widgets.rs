//! Small pieces shared by all tabs.

// ratatui: `Block` is a border with a title, `List` draws `ListItem`s,
// `ListState` has the selection and scroll position, and `Stylize` adds
// `.cyan()` and the like.
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Flex, Layout, Margin, Position, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{
        Block, List, ListItem, ListState, Paragraph, Scrollbar, ScrollbarOrientation,
        ScrollbarState,
    },
};

use crate::{app::Shared, nav::Focus, symbols::Symbols};

/// Terminal rows per search result.
pub const RESULT_HEIGHT: u16 = 2;

/// A border with a title, coloured if the panel has the focus. `impl
/// Into<Line>` takes anything that can become a line, such as a `&str` or a
/// `String`.
pub fn panel(title: impl Into<Line<'static>>, focused: bool) -> Block<'static> {
    let border = if focused {
        Color::Cyan
    } else {
        Color::DarkGray
    };
    Block::bordered()
        .title(title)
        .border_style(Style::new().fg(border))
}

/// How the selected row looks. It is only marked in the panel with the focus.
pub fn selection_style(focused: bool) -> Style {
    if focused {
        Style::new()
            .bg(Color::DarkGray)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::new()
    }
}

/// Draws a list inside a panel, with a scrollbar if it does not fit. All items
/// must be equally high.
pub fn draw_list(
    frame: &mut Frame,
    area: Rect,
    block: Block<'static>,
    items: Vec<ListItem>,
    state: &mut ListState,
    focused: bool,
) {
    let count = items.len();
    let item_height = items.first().map_or(1, ListItem::height).max(1);
    let shown = usize::from(block.inner(area).height) / item_height;
    // Do not stay scrolled past the end when the list gets shorter.
    let last_offset = count.saturating_sub(shown);
    *state.offset_mut() = state.offset().min(last_offset);
    let list = List::new(items)
        .block(block)
        .highlight_style(selection_style(focused));
    frame.render_stateful_widget(list, area, state);
    if last_offset > 0 {
        let mut position = ScrollbarState::new(last_offset + 1)
            .position(state.offset())
            .viewport_content_length(shown);
        let bar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .style(Style::new().fg(if focused { Color::Cyan } else { Color::Gray }));
        // Over the panel's right border, between its corners.
        frame.render_stateful_widget(bar, area.inner(Margin::new(0, 1)), &mut position);
    }
}

/// Steps to hold still before scrolling, so the start can be read.
const MARQUEE_PAUSE: usize = 8;
/// What comes between the end of a scrolling text and its next start.
const MARQUEE_GAP: &str = "   •   ";

/// Text that is too wide scrolls round like a signboard.
/// Sets `active` if it needs to scroll.
pub fn marquee(text: &str, width: usize, step: usize, active: &mut bool) -> String {
    let length = Span::from(text).width();
    if length <= width {
        return text.to_string();
    }
    *active = true;
    let looped: Vec<char> = text.chars().chain(MARQUEE_GAP.chars()).collect();
    // Hold at the start of every lap.
    let offset = (step % (looped.len() + MARQUEE_PAUSE)).saturating_sub(MARQUEE_PAUSE);
    looped.iter().cycle().skip(offset).take(width).collect()
}

/// Draws a tab's search box, and notes where it is for the mouse.
pub fn draw_search(
    frame: &mut Frame,
    shared: &mut Shared,
    area: Rect,
    title: &'static str,
    query: &str,
    focused: bool,
) {
    draw_input(frame, area, title, query, focused);
    shared.hits.search = area;
}

/// A box with one line of text being typed.
pub fn draw_input(frame: &mut Frame, area: Rect, title: &'static str, text: &str, focused: bool) {
    let block = panel(title, focused);
    let inner = block.inner(area);
    let text = Line::from(text);
    // Keep the end of a long text in view, with room for the cursor.
    let width = text.width() as u16;
    let scroll = (width + 1).saturating_sub(inner.width);
    frame.render_widget(Paragraph::new(text).scroll((0, scroll)).block(block), area);
    if focused {
        frame.set_cursor_position(Position::new(inner.x + width - scroll, inner.y));
    }
}

/// One search result: an ID with short details, and a title below.
pub struct ResultRow<'a> {
    pub id: &'a str,
    pub details: String,
    pub title: &'a str,
}

/// Draws the search results. Both FRED series and stocks come in as
/// `ResultRow`s.
pub fn draw_results<'a>(
    frame: &mut Frame,
    shared: &mut Shared,
    area: Rect,
    rows: impl Iterator<Item = ResultRow<'a>>,
    state: &mut ListState,
    focused: bool,
) {
    let block = panel(" Results ", focused);
    shared.hits.results = block.inner(area);
    let width = usize::from(shared.hits.results.width);
    let selected = state.selected().filter(|_| focused);
    let (step, active) = (shared.marquee.step, &mut shared.marquee.active);
    let items = rows.enumerate().map(|(i, row)| {
        let mut fit = |text: &str, width: usize| {
            if selected == Some(i) {
                marquee(text, width, step, active)
            } else {
                text.to_string()
            }
        };
        ListItem::new(vec![
            Line::from(vec![
                Span::from(row.id.to_string()).cyan(),
                Span::from(format!(
                    "  {}",
                    fit(&row.details, width.saturating_sub(row.id.len() + 2))
                ))
                .gray(),
            ]),
            Line::from(format!("  {}", fit(row.title, width.saturating_sub(2)))),
        ])
    });
    draw_list(frame, area, block, items.collect(), state, focused);
}

/// The search box and results shared by the Stocks and Fundamentals tabs.
pub fn draw_symbol_search(
    frame: &mut Frame,
    shared: &mut Shared,
    symbols: &mut Symbols,
    search: Rect,
    results: Rect,
    focus: Focus,
) {
    let query = &symbols.search.query;
    draw_search(
        frame,
        shared,
        search,
        " Search symbols (* = any text) ",
        query,
        focus == Focus::Search,
    );
    let rows = symbols.results.iter().map(|s| ResultRow {
        id: &s.id,
        details: format!("{} · {} · {}", s.kind, s.currency, s.region),
        title: &s.name,
    });
    draw_results(
        frame,
        shared,
        results,
        rows,
        &mut symbols.results_state,
        focus == Focus::Results,
    );
}

/// Text in the middle of an area.
pub fn draw_message(frame: &mut Frame, area: Rect, text: &str) {
    let [middle] = Layout::vertical([Constraint::Length(1)])
        .flex(Flex::Center)
        .areas(area);
    frame.render_widget(
        Paragraph::new(text).alignment(Alignment::Center).gray(),
        middle,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Text that fits stays still. Longer text waits, scrolls, and starts
    /// again.
    #[test]
    fn marquee_scrolls_only_long_text() {
        let mut active = false;
        assert_eq!(marquee("short", 5, 99, &mut active), "short");
        assert!(!active);
        let mut at = |step| marquee("abcdefgh", 4, step, &mut active);
        assert_eq!(at(0), "abcd");
        assert_eq!(at(MARQUEE_PAUSE), "abcd");
        assert_eq!(at(MARQUEE_PAUSE + 4), "efgh");
        assert_eq!(at(MARQUEE_PAUSE + 14), " abc");
        assert_eq!(at(MARQUEE_PAUSE + 15), "abcd");
        assert!(active);
        assert_eq!(marquee("abc", 0, 3, &mut active), "");
    }
}
