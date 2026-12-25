//! Draws the Fundamentals tab: a report, a comparison, or the explained terms.

// ratatui: areas, styled text and lists. The tables here are lists too, as each
// row is one line of text.
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, List, ListItem, Paragraph},
};

use super::{
    chart::{ChartLine, draw_chart},
    format::{format_compact, format_value, humanize},
    layout,
    plot_panel::{color, draw_plot_panel},
    terms::draw_terms,
    valuation::{VALUES_HEIGHT, draw_form, draw_values, input_lines},
    widgets::{draw_list, draw_message, draw_symbol_search, marquee, panel, selection_style},
};
use crate::{
    api::Source,
    app::Shared,
    nav::{Focus, item_at},
    report::{Period, ReportKind, Table, number},
    series::{date_to_x, nearest},
    symbols::Symbols,
    tabs::fundamentals::{Fundamentals, Row},
};

/// Width of a period's column, including the blank before it.
const CELL_WIDTH: usize = 12;

/// The keys to show at the bottom, for the panel with the focus. The limit is
/// 80 characters, the width of a small terminal.
pub fn hints(tab: &Fundamentals) -> &'static str {
    match tab.focus {
        Focus::Search => {
            "Enter search · Esc leave search · Ctrl+U clear · F1-F6 tabs · Ctrl+C quit"
        }
        Focus::Results => "q quit · / search · Enter add · w add and save · Tab panel · F1-F6 tabs",
        Focus::List => {
            "Enter open · ←→ +- fold · Space pick · c compare · d remove · D clear · x files"
        }
        Focus::Table if tab.help.is_some() => "? or Esc close · ↑↓ term · Tab panel · F1-F6 tabs",
        Focus::Table if tab.is_valuing() && tab.comparing => {
            "? help · Esc back · ↑↓ field · c end · a year/qtr · t return · i inputs · v view"
        }
        Focus::Table if tab.is_valuing() => {
            "? help · Esc back · ←→ dates · a qtr · t return · g growth · i inputs · v values"
        }
        Focus::Table if tab.comparing => {
            "? help · Esc back · ↑↓ field · c end · a year/qtr · 1-5 range · v view · s scale"
        }
        Focus::Table => {
            "? help · Esc back · ↑↓ field · ←→ dates · a year/qtr · c compare · r reload"
        }
    }
}

/// Returns the values under the mouse, if it is over a comparison's overlay.
/// The left side is always the same. The right side shows one of three things.
pub fn draw(
    frame: &mut Frame,
    shared: &mut Shared,
    tab: &mut Fundamentals,
    symbols: &mut Symbols,
    area: Rect,
) -> Option<Line<'static>> {
    let [search, side, main] = layout(area);
    let [results, list] = Layout::vertical([Constraint::Fill(2), Constraint::Fill(3)]).areas(side);
    draw_symbol_search(frame, shared, symbols, search, results, tab.focus);
    draw_symbols(frame, shared, tab, symbols, list);
    let mut readout = None;
    if tab.help.is_some() {
        draw_terms(frame, tab, symbols, main);
    } else if tab.comparing {
        readout = draw_comparison(frame, shared, tab, symbols, main);
    } else {
        draw_report(frame, shared, tab, symbols, main);
    }
    if tab.open.is_some() {
        // On the right of the panel's border, over a long title.
        let button = Rect::new(main.right() - 5, main.y, 3, 1);
        let text = if tab.help.is_some() { "[x]" } else { "[?]" };
        frame.render_widget(Span::from(text).yellow().bold(), button);
        shared.hits.help = button;
    }
    if let Some(form) = &tab.form {
        draw_form(frame, &symbols.reports, form);
    }
    readout
}

/// Lists the symbols, with the reports of those that are expanded and how fresh
/// each report is.
fn draw_symbols(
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
                let picked = match (tab.compared.contains(id), tab.plot.get(id)) {
                    (true, Some(p)) if tab.comparing => Span::from("● ").fg(color(p)),
                    (true, _) => Span::from("● "),
                    (false, _) => Span::from("  "),
                };
                let name = if selected == Some(i) {
                    marquee(
                        &entry.symbol.name,
                        width.saturating_sub(id.len() + 8),
                        step,
                        active,
                    )
                } else {
                    entry.symbol.name.clone()
                };
                Line::from(vec![
                    Span::from(if entry.saved { "★ " } else { "  " }).yellow(),
                    picked,
                    Span::from(arrow),
                    Span::from(id.clone()).cyan(),
                    Span::from(format!("  {name}")).gray(),
                ])
            }
            Row::Report(index, kind) => {
                let key = (symbols.entries[index].symbol.id.clone(), kind);
                let note = if symbols.reports.is_loading(&key) {
                    "  loading...".to_string()
                } else {
                    match symbols.reports.get(&key) {
                        Some(loaded) if loaded.missing.is_some() => "  partial".to_string(),
                        Some(loaded) if loaded.fetched.date_naive() == shared.today => {
                            "  ✓".to_string()
                        }
                        Some(loaded) => format!("  {}", loaded.fetched.date_naive()),
                        None => String::new(),
                    }
                };
                let label = Span::from(format!("    {}", kind.label()));
                let is_open = tab.open.as_ref() == Some(&key)
                    || (tab.comparing
                        && tab.compared.contains(&key.0)
                        && tab.open.as_ref().is_some_and(|open| open.1 == kind));
                Line::from(vec![
                    if is_open { label.cyan() } else { label },
                    Span::from(note).gray(),
                ])
            }
        }));
    }
    draw_list(frame, area, block, items, &mut tab.list_state, focused);
}

/// Shows the open report: its table, and a chart of the selected field if there
/// is room for one.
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
        let text = if !symbols.has(Source::Tiingo) {
            Source::Tiingo.setup()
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
    let Some(loaded) = symbols.reports.get(&key) else {
        frame.render_widget(panel(title + " ", focused), area);
        let text = if symbols.reports.is_loading(&key) {
            "Loading..."
        } else {
            symbols.reports.problem(&key).unwrap_or("Not loaded")
        };
        return draw_message(frame, inner, text);
    };
    let Some(table) = tab.table(symbols) else {
        return;
    };
    if let Some(currency) = table.currency() {
        title += &format!(" · {currency}");
    }
    title += split_note(key.1, symbols.reports.splits(&key.0).is_some());
    if let Some(missing) = loaded.missing {
        title += &format!(" · {missing}");
    }
    let source = match key.1 {
        kind if kind.is_calculated() => "calculated",
        kind => kind.sources()[0].name(),
    };
    title += &format!(" · {source}, {} ", loaded.fetched.date_naive());
    frame.render_widget(panel(title, focused), area);

    if table.rows.is_empty() {
        return draw_message(frame, inner, "Nothing reported");
    }
    let shows_values = tab.shows_values && key.1 == ReportKind::Dcf;
    let inner = if key.1 == ReportKind::Dcf {
        let below = if shows_values { VALUES_HEIGHT } else { 6 };
        draw_inputs(frame, symbols, std::slice::from_ref(&key.0), inner, below)
    } else {
        inner
    };
    let chart_height = match inner.height {
        height if shows_values && height < VALUES_HEIGHT + 4 => height, // no table
        height if shows_values => VALUES_HEIGHT.max(height * 2 / 5),
        height if height >= 14 => height * 2 / 5,
        _ => 0,
    };
    let [table_area, chart_area] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(chart_height)]).areas(inner);
    draw_table(frame, shared, tab, &table, table_area);
    if shows_values {
        draw_values(frame, symbols.reports.valued(&key.0), chart_area);
    } else if chart_height > 0 {
        let field = tab.selected_field(symbols);
        draw_field_chart(frame, shared, field, &table, chart_area);
    }
}

/// Draws the inputs of a valuation at the top, but leaves at least the height
/// `below` for the rest. Returns the area that is left.
fn draw_inputs(
    frame: &mut Frame,
    symbols: &Symbols,
    ids: &[String],
    area: Rect,
    below: u16,
) -> Rect {
    let mut lines = input_lines(&symbols.reports, ids, area.width);
    lines.truncate(usize::from(area.height.saturating_sub(below)));
    let [top, rest] =
        Layout::vertical([Constraint::Length(lines.len() as u16), Constraint::Min(0)]).areas(area);
    frame.render_widget(Paragraph::new(lines), top);
    rest
}

/// Says whether per-share figures are in today's shares.
fn split_note(kind: ReportKind, splits_known: bool) -> &'static str {
    match kind {
        _ if !kind.is_adjusted_here() => "",
        _ if splits_known => " · split-adjusted",
        _ => " · NOT split-adjusted",
    }
}

/// One report: a column per period.
fn draw_table(
    frame: &mut Frame,
    shared: &mut Shared,
    tab: &mut Fundamentals,
    table: &Table,
    area: Rect,
) {
    let headers = table
        .rows
        .iter()
        .map(|row| ([row[0].clone(), String::new()], Color::Cyan))
        .collect();
    let rows = table.fields().into_iter().map(|column| {
        let cells = table.rows.iter().map(|row| row[column].clone()).collect();
        (table.columns[column].clone(), cells)
    });
    draw_grid(frame, shared, tab, headers, rows.collect(), area);
}

/// Several stocks: a column per stock with its latest figures, and a plot of
/// the selected field.
fn draw_comparison(
    frame: &mut Frame,
    shared: &mut Shared,
    tab: &mut Fundamentals,
    symbols: &Symbols,
    area: Rect,
) -> Option<Line<'static>> {
    tab.update_comparison(symbols);
    let (_, kind) = tab.open.clone()?;
    let tables = tab.compared_tables(symbols);
    let [table_area, plot_area] =
        Layout::vertical([Constraint::Fill(1), Constraint::Fill(1)]).areas(area);

    let mut title = format!(" Compare · {}", kind.label());
    if kind.has_quarterly() {
        title += match (tab.period, kind) {
            (Period::Annual, _) => " · Annual",
            (Period::Quarterly, ReportKind::Ratios) => " · Trailing 4 quarters",
            (Period::Quarterly, _) => " · Quarterly",
        };
    }
    let splits_known = tables
        .iter()
        .all(|(id, table)| table.is_none() || symbols.reports.splits(id).is_some());
    title += split_note(kind, splits_known);
    let missing = |id: &String| {
        let missing = symbols.reports.get(&(id.clone(), kind))?.missing?;
        Some(format!(" · {id}: {missing}"))
    };
    title += &tables
        .iter()
        .find_map(|(id, _)| missing(id))
        .unwrap_or_default();
    let block = panel(title + " · latest values ", tab.focus == Focus::Table);
    let inner = block.inner(table_area);
    frame.render_widget(block, table_area);
    let inner = if kind == ReportKind::Dcf {
        draw_inputs(frame, symbols, &tab.compared, inner, 6)
    } else {
        inner
    };

    // The latest row may be part of a year, so say when it is from.
    let headers: Vec<_> = tables
        .iter()
        .map(|(id, table)| {
            let date = table
                .as_ref()
                .and_then(|t| t.rows.first())
                .map(|row| row[0].clone());
            let missing = if symbols.reports.is_loading(&(id.clone(), kind)) {
                "loading"
            } else {
                "no data"
            };
            // In the colour of its line below.
            let color = tab.plot.get(id).map_or(Color::Cyan, color);
            let text = [id.clone(), date.unwrap_or_else(|| missing.into())];
            (text, color)
        })
        .collect();
    let rows = tab.fields(symbols).into_iter().map(|field| {
        let cells = tables.iter().map(|(_, table)| {
            let table = table.as_ref()?;
            let column = table.columns.iter().position(|c| *c == field)?;
            Some(table.rows.first()?[column].clone())
        });
        let cells = cells.map(Option::unwrap_or_default).collect();
        (field, cells)
    });
    draw_grid(frame, shared, tab, headers, rows.collect(), inner);
    let list = tab.rows(symbols);
    let pointed = shared
        .mouse
        .and_then(|pos| item_at(shared.hits.list, pos, &tab.list_state, list.len(), 1))
        .map(|i| match list[i] {
            // A report counts as its symbol.
            Row::Symbol(index) | Row::Report(index, _) => symbols.entries[index].symbol.id.as_str(),
        });
    draw_plot_panel(
        frame,
        shared,
        &mut tab.plot,
        plot_area,
        pointed,
        "No data for these stocks",
    )
}

/// A table of labelled fields. Headers have two lines, of which the second is
/// left out if it is always empty.
fn draw_grid(
    frame: &mut Frame,
    shared: &mut Shared,
    tab: &mut Fundamentals,
    headers: Vec<([String; 2], Color)>,
    rows: Vec<(String, Vec<String>)>,
    area: Rect,
) {
    let width = usize::from(area.width);
    let label_width = (width / 2).min(36);
    let shown = ((width - label_width) / CELL_WIDTH).max(1);
    tab.first_column = tab.first_column.min(headers.len().saturating_sub(shown));
    let columns = tab.first_column..(tab.first_column + shown).min(headers.len());

    let header_height = if headers.iter().all(|(h, _)| h[1].is_empty()) {
        1
    } else {
        2
    };
    let [header_area, body] =
        Layout::vertical([Constraint::Length(header_height), Constraint::Min(0)]).areas(area);
    let position = if headers.len() > shown {
        format!("{}-{} of {}", columns.start + 1, columns.end, headers.len())
    } else {
        String::new()
    };
    let header_lines = [0, 1].map(|line| {
        let corner = if line == 0 { position.as_str() } else { "" };
        let mut spans = vec![Span::from(format!("{corner:label_width$}")).cyan()];
        for (header, color) in &headers[columns.clone()] {
            spans.push(Span::from(cell(&header[line])).fg(*color));
        }
        Line::from(spans)
    });
    frame.render_widget(Paragraph::new(header_lines.to_vec()), header_area);

    shared.hits.table = body;
    let focused = tab.focus == Focus::Table;
    let selected = tab.table_state.selected();
    let (step, active) = (shared.marquee.step, &mut shared.marquee.active);
    let items = rows.into_iter().enumerate().map(|(i, (field, cells))| {
        let label = humanize(&field);
        let label = if focused && selected == Some(i) {
            marquee(&label, label_width - 1, step, active)
        } else {
            label.chars().take(label_width - 1).collect()
        };
        let mut line = format!("{label:label_width$}");
        for text in &cells[columns.clone()] {
            line += &match number(text) {
                Some(value) => cell(&format_compact(value)),
                None if text.is_empty() => cell("–"),
                None => cell(text),
            };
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
    // Drawing an empty list would drop the selection, which must last until
    // the data arrives.
    if !list.is_empty() {
        frame.render_stateful_widget(list, body, &mut tab.table_state);
    }
}

/// Right-aligned, with a blank between columns even for long text.
fn cell(text: &str) -> String {
    let text: String = text.chars().take(CELL_WIDTH - 1).collect();
    format!("{text:>CELL_WIDTH$}")
}

/// Draws one field of a report over time, with its latest value above it, or
/// the one under the mouse.
fn draw_field_chart(
    frame: &mut Frame,
    shared: &Shared,
    field: Option<String>,
    table: &Table,
    area: Rect,
) {
    let [title_area, chart_area] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
    let Some(name) = field else {
        return;
    };
    let Some(column) = table.columns.iter().position(|c| *c == name) else {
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
        let lines = [ChartLine {
            color: Color::LightCyan,
            points: &xy,
            thick: false,
        }];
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
