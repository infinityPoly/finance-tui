//! Draws the ETFs tab: an overview, a breakdown or the holdings of a fund.

// ratatui: `Paragraph` shows lines of text, and `List` rows to select.
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{ListItem, Paragraph},
};

use super::{
    format::{format_compact, format_value, humanize, wrap},
    holdings::{Column, Contents, draw_holdings},
    layout,
    widgets::{draw_list, draw_message, draw_symbol_search, marquee, panel},
};
use crate::{
    api::Source,
    app::Shared,
    funds::{Fact, facts},
    nav::Focus,
    report::{ReportKind, number},
    symbols::Symbols,
    tabs::etfs::{Etfs, Page, listed_funds, table},
    terms::explain,
};

/// The columns of the holdings, the most important first.
const COLUMNS: [Column; 5] = [
    Column {
        title: "Ticker",
        field: "ticker",
        width: 6,
    },
    Column {
        title: "%",
        field: "percent",
        width: 6,
    },
    Column {
        title: "Value",
        field: "value",
        width: 8,
    },
    Column {
        title: "Country",
        field: "country",
        width: 7,
    },
    Column {
        title: "Type",
        field: "type",
        width: 27,
    },
];
/// The same for funds with many bonds, which have no tickers.
const BOND_COLUMNS: [Column; 5] = [
    Column {
        title: "%",
        field: "percent",
        width: 6,
    },
    Column {
        title: "Coupon %",
        field: "coupon_pct",
        width: 8,
    },
    Column {
        title: "Maturity",
        field: "maturity",
        width: 10,
    },
    Column {
        title: "Value",
        field: "value",
        width: 8,
    },
    Column {
        title: "Type",
        field: "type",
        width: 27,
    },
];

/// The keys to show at the bottom, for the panel with the focus.
pub fn hints(tab: &Etfs) -> &'static str {
    match tab.focus {
        _ if tab.holdings.typing => "Type a name or ticker · Enter done · Esc show all",
        Focus::Search => {
            "Enter search · Esc leave search · Ctrl+U clear · F1-F6 tabs · Ctrl+C quit"
        }
        Focus::Results => "q quit · / search · Enter add · w add and save · Tab panel · F1-F6 tabs",
        Focus::List => {
            "Enter open · 1-3 page · w keep · d remove · D clear all · S save list · / search"
        }
        Focus::Table if tab.page == Page::Holdings => {
            "1-3 page · Enter add/remove stock · f filter · S save holdings · Esc back"
        }
        Focus::Table => "1-3 page · ↑↓ select · S save holdings · r reload · Esc back",
    }
}

/// The left side is like that of Stocks. The right side shows the open fund.
pub fn draw(
    frame: &mut Frame,
    shared: &mut Shared,
    tab: &mut Etfs,
    symbols: &mut Symbols,
    area: Rect,
) {
    let [search, side, main] = layout(area);
    let [results, list] = Layout::vertical([Constraint::Fill(1), Constraint::Fill(1)]).areas(side);
    draw_symbol_search(frame, shared, symbols, search, results, tab.focus);
    draw_funds(frame, shared, tab, symbols, list);

    let focused = tab.focus == Focus::Table;
    let Some(id) = tab.open.clone() else {
        let block = panel(" Fund ", focused);
        let inner = block.inner(main);
        frame.render_widget(block, main);
        let hint = if !symbols.has(Source::SecEtf) {
            Source::SecEtf.setup()
        } else if listed_funds(symbols).is_empty() {
            "Search for an ETF, such as VOO or BND"
        } else {
            "Press Enter on a fund to open it"
        };
        return draw_message(frame, inner, hint);
    };
    let name = table(&id, ReportKind::EtfFacts, symbols)
        .and_then(|t| t.rows.iter().find(|row| row[0] == "name"))
        .map(|row| format!("· {} ", row[1]));
    let block = panel(format!(" {id} {}", name.unwrap_or_default()), focused);
    let inner = block.inner(main);
    frame.render_widget(block, main);
    let [pages, body] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(inner);
    draw_pages(frame, shared, tab.page, pages);

    let key = (id.clone(), ReportKind::EtfHoldings);
    if symbols.reports.get(&key).is_none() {
        let text = if symbols.reports.is_loading(&key) {
            "Reading the fund's filings at the SEC, which can take half a minute..."
        } else {
            let problem = symbols.reports.problem(&key);
            problem.unwrap_or("Press Enter on the fund to load it")
        };
        let lines: Vec<Line> = wrap(text, usize::from(body.width))
            .into_iter()
            .map(Line::from)
            .collect();
        frame.render_widget(Paragraph::new(lines).centered().gray(), body);
        return;
    }
    match tab.page {
        Page::Overview => draw_overview(frame, shared, tab, &facts(&id, symbols), body),
        Page::Breakdown => draw_breakdown(frame, shared, tab, symbols, body),
        Page::Holdings => {
            let Some(holdings) = table(&id, ReportKind::EtfHoldings, symbols) else {
                return;
            };
            let bonds = table(&id, ReportKind::EtfFacts, symbols)
                .is_some_and(|t| t.rows.iter().any(|row| row[0] == "average_maturity_years"));
            let columns = if bonds { &BOND_COLUMNS } else { &COLUMNS };
            draw_holdings(
                frame,
                shared,
                &mut tab.holdings,
                Contents {
                    table: holdings,
                    columns,
                    symbols,
                },
                focused,
                body,
            );
        }
    }
}

/// The buttons for the pages.
fn draw_pages(frame: &mut Frame, shared: &mut Shared, open: Page, area: Rect) {
    let mut x = area.x;
    for (i, page) in Page::ALL.into_iter().enumerate() {
        let label = format!(" {} {} ", i + 1, page.label());
        let rect = Rect::new(x, area.y, label.len() as u16, 1).intersection(area);
        let style = if page == open {
            Style::new().fg(Color::Black).bg(Color::Cyan)
        } else {
            Style::new().fg(Color::Gray)
        };
        frame.render_widget(Span::styled(label, style), rect);
        shared.hits.pages.push((rect, page));
        x = rect.right() + 1;
    }
}

/// Lists the funds among the symbols.
fn draw_funds(
    frame: &mut Frame,
    shared: &mut Shared,
    tab: &mut Etfs,
    symbols: &Symbols,
    area: Rect,
) {
    let focused = tab.focus == Focus::List;
    let block = panel(" Funds ", focused);
    shared.hits.list = block.inner(area);
    let width = usize::from(shared.hits.list.width);
    let selected = tab.list_state.selected().filter(|_| focused);
    let (step, active) = (shared.marquee.step, &mut shared.marquee.active);
    let items = listed_funds(symbols)
        .into_iter()
        .enumerate()
        .map(|(i, index)| {
            let entry = &symbols.entries[index];
            let id = &entry.symbol.id;
            let star = if entry.saved { "★ " } else { "  " };
            let key = (id.clone(), ReportKind::EtfHoldings);
            let note = if symbols.reports.is_loading(&key) {
                " loading..."
            } else {
                ""
            };
            let name = &entry.symbol.name;
            let name = if selected == Some(i) {
                let used = 4 + id.len() + note.len();
                marquee(name, width.saturating_sub(used), step, active)
            } else {
                name.clone()
            };
            let mut id = Span::from(id.clone());
            if tab.open.as_deref() == Some(&*entry.symbol.id) {
                id = id.cyan();
            }
            ListItem::new(Line::from(vec![
                Span::from(star).yellow(),
                id,
                Span::from(note).gray(),
                Span::from(format!("  {name}")).gray(),
            ]))
        });
    draw_list(
        frame,
        area,
        block,
        items.collect(),
        &mut tab.list_state,
        focused,
    );
}

/// A fact's name, without its unit.
fn label(field: &str) -> String {
    let unit = ["_pct", "_years"]
        .iter()
        .find_map(|unit| field.strip_suffix(unit));
    humanize(unit.unwrap_or(field))
}

/// A fact's value, with its unit.
pub fn value(field: &str, value: &str) -> String {
    let Some(amount) = number(value) else {
        return if value.is_empty() {
            "–".into()
        } else {
            value.into()
        };
    };
    match field {
        "net_assets" | "net_flow_3_months" | "lending_income" | "total_value" => {
            let sign = if amount < 0.0 { "-" } else { "" };
            format!("{sign}${}", format_compact(amount.abs()))
        }
        _ if field.ends_with("_pct") => format!("{}%", format_value(amount)),
        _ if field.ends_with("_years") => format!("{} years", format_value(amount)),
        _ => format_value(amount),
    }
}

/// Lists the facts, and explains the selected one below.
fn draw_overview(
    frame: &mut Frame,
    shared: &mut Shared,
    tab: &mut Etfs,
    facts: &[Fact],
    area: Rect,
) {
    // The text about the strategy is long, so give the lower part some room.
    let below = (area.height / 2).clamp(5, 12);
    let [list, detail] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(below)]).areas(area);
    shared.hits.table = list;
    let focused = tab.focus == Focus::Table;
    let label_width = 26.min(usize::from(area.width) / 2);
    let room = usize::from(area.width).saturating_sub(label_width + 1);
    let items = facts.iter().map(|fact| {
        let text = value(&fact.field, &fact.value);
        let text = if text.chars().count() > room {
            text.chars()
                .take(room.saturating_sub(1))
                .chain(['…'])
                .collect()
        } else {
            text
        };
        let label: String = label(&fact.field).chars().take(label_width - 1).collect();
        ListItem::new(Line::from(vec![
            Span::from(format!("{label:label_width$}")).gray(),
            Span::from(text),
        ]))
    });
    let selected = tab
        .facts_state
        .selected()
        .unwrap_or(0)
        .min(facts.len().saturating_sub(1));
    tab.facts_state.select(Some(selected));
    let block = ratatui::widgets::Block::new();
    draw_list(
        frame,
        list,
        block,
        items.collect(),
        &mut tab.facts_state,
        focused,
    );

    let Some(fact) = facts.get(selected) else {
        return;
    };
    let block = panel(format!(" {} ", label(&fact.field)), false);
    let width = usize::from(block.inner(detail).width);
    let mut lines = Vec::new();
    let text = value(&fact.field, &fact.value);
    lines.extend(wrap(&text, width).into_iter().map(Line::from));
    let about = explain(&fact.field).unwrap_or_default();
    lines.extend(
        wrap(about, width)
            .into_iter()
            .map(|line| Line::from(line).gray()),
    );
    // The source is short and matters, so keep it in view.
    let height = usize::from(block.inner(detail).height);
    lines.truncate(height.saturating_sub(1));
    lines.push(Line::from(fact.source.clone()).dark_gray());
    frame.render_widget(Paragraph::new(lines).block(block), detail);
}

/// Shows how the fund's money is spread, with a bar for each part.
fn draw_breakdown(
    frame: &mut Frame,
    shared: &mut Shared,
    tab: &mut Etfs,
    symbols: &Symbols,
    area: Rect,
) {
    let id = tab.open.clone().unwrap_or_default();
    let Some(table) = table(&id, ReportKind::EtfBreakdown, symbols) else {
        return;
    };
    shared.hits.table = area;
    let focused = tab.focus == Focus::Table;
    let width = usize::from(area.width);
    let (group_width, name_width) = (11, (width / 3).clamp(12, 34));
    let bar_width = width.saturating_sub(group_width + name_width + 10);
    let mut group = "";
    let items = table.rows.iter().map(|row| {
        // The group is only written once, on its first row.
        let first = if group == row[0] { "" } else { &row[0] };
        group = &row[0];
        let percent = number(&row[2]).unwrap_or_default();
        let bar = (percent / 100.0).clamp(0.0, 1.0) * bar_width as f64;
        let name: String = row[1].chars().take(name_width - 1).collect();
        ListItem::new(Line::from(vec![
            Span::from(format!("{first:group_width$}")).cyan(),
            Span::from(format!("{name:name_width$}")),
            Span::from(format!("{percent:>7.2}% ")),
            Span::from("█".repeat(bar.round() as usize)).cyan(),
        ]))
    });
    let items: Vec<ListItem> = items.collect();
    let selected = tab.breakdown_state.selected().unwrap_or(0);
    tab.breakdown_state
        .select(Some(selected.min(items.len().saturating_sub(1))));
    let block = ratatui::widgets::Block::new();
    draw_list(frame, area, block, items, &mut tab.breakdown_state, focused);
}
