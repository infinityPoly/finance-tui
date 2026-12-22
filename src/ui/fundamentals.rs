use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, List, ListItem},
};

use super::{
    chart::draw_chart,
    format::{format_compact, format_value, humanize},
    layout,
    widgets::{draw_message, draw_symbol_search, marquee, panel, selection_style},
};
use crate::{
    app::Shared,
    nav::Focus,
    report::{Period, Table, number},
    series::{date_to_x, nearest},
    symbols::{NO_KEY, Symbols},
    tabs::fundamentals::{Fundamentals, Row},
};

/// Width of a period's column, including the blank before it.
const CELL_WIDTH: usize = 12;

pub fn hints(tab: &Fundamentals) -> &'static str {
    match tab.focus {
        Focus::Search => {
            "Enter search · Esc leave search · Ctrl+U clear · F1-F3 tabs · Ctrl+C quit"
        }
        Focus::Results => "q quit · / search · Enter add · w add and save · Tab panel · F1-F3 tabs",
        Focus::List => {
            "q quit · Enter open · a annual/quarterly · w save · d remove · x X delete cache"
        }
        Focus::Table => "q quit · Esc back · ↑↓ field · ←→ period · a annual/quarterly · Tab panel",
    }
}

pub fn draw(
    frame: &mut Frame,
    shared: &mut Shared,
    tab: &mut Fundamentals,
    symbols: &mut Symbols,
    area: Rect,
) {
    let [search, side, main] = layout(area);
    let [results, list] = Layout::vertical([Constraint::Fill(2), Constraint::Fill(3)]).areas(side);
    draw_symbol_search(frame, shared, symbols, search, results, tab.focus);
    draw_list(frame, shared, tab, symbols, list);
    draw_report(frame, shared, tab, symbols, main);
}

fn draw_list(
    frame: &mut Frame,
    shared: &mut Shared,
    tab: &mut Fundamentals,
    symbols: &Symbols,
    area: Rect,
) {
    let focused = tab.focus == Focus::List;
    let block = panel(" Symbols and reports ", focused);
    shared.hits.list = block.inner(area);
    let width = usize::from(shared.hits.list.width);
    let selected = tab.list_state.selected().filter(|_| focused);
    let (step, active) = (shared.marquee.step, &mut shared.marquee.active);
    let mut items = Vec::new();
    for (i, row) in tab.rows(symbols).into_iter().enumerate() {
        items.push(ListItem::new(match row {
            Row::Symbol(index) => {
                let entry = &symbols.entries[index];
                let id = &entry.symbol.id;
                let arrow = match (entry.symbol.is_equity(), tab.is_expanded(id)) {
                    (false, _) => "  ",
                    (true, false) => "▸ ",
                    (true, true) => "▾ ",
                };
                let name = if selected == Some(i) {
                    marquee(
                        &entry.symbol.name,
                        width.saturating_sub(id.len() + 6),
                        step,
                        active,
                    )
                } else {
                    entry.symbol.name.clone()
                };
                Line::from(vec![
                    Span::from(if entry.saved { "★ " } else { "  " }).yellow(),
                    Span::from(arrow),
                    Span::from(id.clone()).cyan(),
                    Span::from(format!("  {name}")).gray(),
                ])
            }
            Row::Report(index, kind) => {
                let key = (symbols.entries[index].symbol.id.clone(), kind);
                let note = if tab.loading.contains(&key) {
                    "  loading...".to_string()
                } else {
                    match tab.loaded.get(&key) {
                        Some(loaded) if loaded.date == shared.today => "  ✓".to_string(),
                        Some(loaded) => format!("  {}", loaded.date),
                        None => String::new(),
                    }
                };
                let label = Span::from(format!("      {}", kind.label()));
                let is_open = tab.open.as_ref() == Some(&key);
                Line::from(vec![
                    if is_open { label.cyan() } else { label },
                    Span::from(note).gray(),
                ])
            }
        }));
    }
    let list = List::new(items)
        .block(block)
        .highlight_style(selection_style(focused));
    frame.render_stateful_widget(list, area, &mut tab.list_state);
}

fn draw_report(
    frame: &mut Frame,
    shared: &mut Shared,
    tab: &mut Fundamentals,
    symbols: &Symbols,
    area: Rect,
) {
    let focused = tab.focus == Focus::Table;
    let inner = Block::bordered().inner(area);
    let Some(key) = tab.open.clone() else {
        frame.render_widget(panel(" Report ", focused), area);
        let text = if !symbols.has_key() {
            NO_KEY
        } else if symbols.entries.is_empty() {
            "Search for a company and press Enter on a result"
        } else {
            "Press Enter on a symbol, then on a report"
        };
        return draw_message(frame, inner, text);
    };

    let mut title = format!(" {} · {}", key.0, key.1.label());
    if key.1.has_quarterly() {
        title += if tab.period == Period::Annual {
            " · Annual"
        } else {
            " · Quarterly"
        };
    }
    let Some(loaded) = tab.loaded.get(&key) else {
        frame.render_widget(panel(title + " ", focused), area);
        let text = if tab.loading.contains(&key) {
            "Loading..."
        } else {
            "Not loaded"
        };
        return draw_message(frame, inner, text);
    };
    let table = loaded.report.table(tab.period).clone();
    if let Some(currency) = table.currency() {
        title += &format!(" · {currency}");
    }
    title += &format!(" · from {} ", loaded.date);
    frame.render_widget(panel(title, focused), area);

    if table.rows.is_empty() {
        return draw_message(frame, inner, "Nothing reported");
    }
    let chart_height = if inner.height >= 14 {
        inner.height * 2 / 5
    } else {
        0
    };
    let [table_area, chart_area] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(chart_height)]).areas(inner);
    draw_table(frame, shared, tab, &table, table_area);
    if chart_height > 0 {
        draw_field_chart(frame, shared, tab, &table, chart_area);
    }
}

fn draw_table(
    frame: &mut Frame,
    shared: &mut Shared,
    tab: &mut Fundamentals,
    table: &Table,
    area: Rect,
) {
    let width = usize::from(area.width);
    let label_width = (width / 2).min(36);
    let shown = ((width - label_width) / CELL_WIDTH).max(1);
    tab.first_period = tab.first_period.min(table.rows.len().saturating_sub(shown));
    let periods = &table.rows[tab.first_period..(tab.first_period + shown).min(table.rows.len())];

    let [header_area, body] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
    let position = if table.rows.len() > shown {
        format!(
            "{}-{} of {}",
            tab.first_period + 1,
            tab.first_period + periods.len(),
            table.rows.len()
        )
    } else {
        String::new()
    };
    let mut header = format!("{position:label_width$}");
    for row in periods {
        header += &format!("{:>CELL_WIDTH$}", row[0]);
    }
    frame.render_widget(Line::from(header).cyan(), header_area);

    shared.hits.table = body;
    let focused = tab.focus == Focus::Table;
    let selected = tab.table_state.selected();
    let (step, active) = (shared.marquee.step, &mut shared.marquee.active);
    let items = table.fields().into_iter().enumerate().map(|(i, column)| {
        let label = humanize(&table.columns[column]);
        let label = if focused && selected == Some(i) {
            marquee(&label, label_width - 1, step, active)
        } else {
            label.chars().take(label_width - 1).collect()
        };
        let mut line = format!("{label:label_width$}");
        for row in periods {
            let text = match number(&row[column]) {
                Some(value) => format_compact(value),
                None if row[column].is_empty() => "–".into(),
                None => row[column].clone(),
            };
            // Keep a blank between columns, even for long text.
            let text: String = text.chars().take(CELL_WIDTH - 1).collect();
            line += &format!("{text:>CELL_WIDTH$}");
        }
        ListItem::new(line)
    });
    // The chart follows the selected row, so mark it even without focus.
    let highlight = if focused {
        selection_style(true)
    } else {
        Style::new().fg(Color::Cyan)
    };
    let list = List::new(items).highlight_style(highlight);
    frame.render_stateful_widget(list, body, &mut tab.table_state);
}

fn draw_field_chart(
    frame: &mut Frame,
    shared: &Shared,
    tab: &Fundamentals,
    table: &Table,
    area: Rect,
) {
    let [title_area, chart_area] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
    let Some((name, column)) = tab.selected_field() else {
        return;
    };
    let points = table.points(column);
    let mut title = vec![Span::from(humanize(&name)).bold().light_cyan()];
    if let [first, .., last] = &points[..] {
        let xy: Vec<_> = points
            .iter()
            .map(|p| (date_to_x(p.date), p.value))
            .collect();
        let bounds = [date_to_x(first.date), date_to_x(last.date)];
        let lines = [(Color::LightCyan, xy.as_slice())];
        let hover = draw_chart(frame, chart_area, &lines, bounds, shared.mouse, chart_area);
        if let Some(point) = hover.and_then(|x| nearest(&points, x)).or(Some(*last)) {
            title.push(Span::from(format!(
                "  {}  {}",
                format_value(point.value),
                point.date
            )));
        }
    } else {
        draw_message(frame, chart_area, "Not enough numbers to chart this row");
    }
    frame.render_widget(Line::from(title), title_area);
}
