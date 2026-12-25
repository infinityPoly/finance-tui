//! Draws the Lists tab, and the form that saves a list.

// ratatui: areas, styled text and lists. `Clear` empties an area, so that the
// form can be drawn over a tab.
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Stylize,
    text::{Line, Span},
    widgets::{Clear, ListItem, Paragraph},
};

use super::{
    format::wrap,
    side_width,
    widgets::{draw_input, draw_list, marquee, panel},
};
use crate::{
    app::Shared,
    lists::{Kind, List},
    nav::Focus,
    tabs::lists::{Current, Lists, Outcome, SaveForm},
};

/// The keys to show at the bottom.
pub const HINTS: &str =
    "q quit · Enter load · a add to tab · S save list · d delete · Tab panel · F1-F6";

/// Draws the names on the left and the selected list on the right.
pub fn draw(
    frame: &mut Frame,
    shared: &mut Shared,
    tab: &mut Lists,
    current: &Current,
    area: Rect,
) {
    let [side, main] =
        Layout::horizontal([Constraint::Length(side_width(area)), Constraint::Min(0)]).areas(area);
    draw_names(frame, shared, tab, current, side);
    if let Some(list) = tab.selected().cloned() {
        draw_details(frame, shared, tab, &list, current, main);
    }
}

/// Whether a list is loaded, and is still what its tab holds.
pub fn note(tab: &Lists, list: &List, current: &Current) -> &'static str {
    if !tab.is_loaded(list) {
        ""
    } else if list.has_same_items(current.of(list.kind())) {
        "loaded"
    } else {
        "loaded, changed"
    }
}

/// Lists the names of all lists, and marks those that are loaded.
fn draw_names(
    frame: &mut Frame,
    shared: &mut Shared,
    tab: &mut Lists,
    current: &Current,
    area: Rect,
) {
    let focused = tab.focus == Focus::List;
    let block = panel(" Lists ", focused);
    shared.hits.list = block.inner(area);
    let items = tab.library.all().into_iter().map(|list| {
        let mut details = list.kind().label().to_string();
        if tab.library.is_own(&list.name) {
            details += ", yours";
        }
        let note = note(tab, list, current);
        if !note.is_empty() {
            details += &format!(", {note}");
        }
        let dot = if note.is_empty() { "  " } else { "● " };
        ListItem::new(Line::from(vec![
            Span::from(dot).light_green(),
            Span::from(list.name.clone()).cyan(),
            Span::from(format!("  {details}")).gray(),
        ]))
    });
    let items = items.collect();
    draw_list(frame, area, block, items, &mut tab.list_state, focused);
}

/// Shows a list's description, and below it what is in the list.
fn draw_details(
    frame: &mut Frame,
    shared: &mut Shared,
    tab: &mut Lists,
    list: &List,
    current: &Current,
    area: Rect,
) {
    let kind = list.kind();
    let mut text = wrap(&list.description, usize::from(area.width.saturating_sub(2)));
    if text.is_empty() {
        text.push("No description".into());
    }
    // Leave room for a few of the contents.
    let room = usize::from(area.height.saturating_sub(8)).max(1);
    if text.len() > room {
        text.truncate(room);
        text[room - 1] += "…";
    }
    let [top, bottom] = Layout::vertical([
        Constraint::Length(text.len() as u16 + 2),
        Constraint::Min(0),
    ])
    .areas(area);
    let note = match note(tab, list, current) {
        "" => String::new(),
        note => format!("({note}) "),
    };
    let text: Vec<Line> = text.into_iter().map(Line::from).collect();
    let block = panel(format!(" {} {note}", list.name), false);
    frame.render_widget(Paragraph::new(text).block(block), top);

    let focused = tab.focus == Focus::Table;
    let items = list.items();
    let (shown, is_plotted) = match kind {
        Kind::Fred => (" · ● plotted ○ hidden", true),
        Kind::Stocks => (" · ● plotted ○ not plotted", true),
        Kind::Etfs | Kind::Firms => ("", false),
    };
    let title = format!(" {}{shown} ", kind.count(items.len()));
    let block = panel(title, focused);
    shared.hits.table = block.inner(bottom);
    let width = usize::from(shared.hits.table.width);
    let selected = tab.item_state.selected().filter(|_| focused);
    let (step, active) = (shared.marquee.step, &mut shared.marquee.active);
    let id_width = items.iter().map(|i| i.id.len()).max().unwrap_or(0);
    let rows = items.iter().enumerate().map(|(i, item)| {
        let title = if selected == Some(i) {
            let room = width.saturating_sub(id_width + 4);
            marquee(item.title, room, step, active)
        } else {
            item.title.to_string()
        };
        ListItem::new(Line::from(vec![
            Span::from(match (is_plotted, item.plotted) {
                (false, _) => "  ",
                (true, true) => "● ",
                (true, false) => "○ ",
            })
            .cyan(),
            Span::from(format!("{:id_width$}", item.id)),
            Span::from(format!("  {title}")).gray(),
        ]))
    });
    let rows = rows.collect();
    draw_list(frame, bottom, block, rows, &mut tab.item_state, focused);
}

/// The form for saving a list, over whatever tab is open.
pub fn draw_form(frame: &mut Frame, tab: &Lists, form: &SaveForm) {
    let area = frame
        .area()
        .centered(Constraint::Max(76), Constraint::Length(10));
    frame.render_widget(Clear, area);
    let title = if form.from_holdings {
        " Save holdings as a list for Stocks ".into()
    } else {
        format!(" Save what is in {} as a list ", form.list.kind().label())
    };
    let block = panel(title, true);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [name, description, note, hint] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(inner);
    let on_name = !form.on_description;
    draw_input(frame, name, " Name ", &form.name.query, on_name);
    let text = &form.description.query;
    draw_input(frame, description, " Description ", text, !on_name);
    let line = match tab.outcome(form) {
        Outcome::Fine(text) => Line::from(text).light_green(),
        Outcome::Warning(text) => Line::from(text).light_yellow(),
        Outcome::Impossible(text) => Line::from(text).light_red(),
    };
    frame.render_widget(line, note);
    let keys = "Enter save · Tab other box · Ctrl+U clear · Esc cancel";
    frame.render_widget(Line::from(keys).dark_gray(), hint);
}
