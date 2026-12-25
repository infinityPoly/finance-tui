//! Draws the 13F tab: investment firms, and what the open one holds.

// ratatui: `Paragraph` shows lines of text, and `ListItem` is a row to select.
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Stylize,
    text::{Line, Span},
    widgets::{ListItem, Paragraph},
};

use super::{
    etfs::value,
    format::wrap,
    holdings::{Column, Contents, draw_holdings},
    layout,
    widgets::{ResultRow, draw_list, draw_message, draw_results, draw_search, marquee, panel},
};
use crate::{
    api::Source,
    app::Shared,
    nav::Focus,
    report::{ReportKind, number},
    symbols::Symbols,
    tabs::firms::{Firms, is_holder},
};

/// The columns of the holdings, the most important first.
const COLUMNS: [Column; 6] = [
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
        title: "Change",
        field: "change",
        width: 8,
    },
    Column {
        title: "Value",
        field: "value",
        width: 8,
    },
    Column {
        title: "Shares",
        field: "shares",
        width: 9,
    },
    Column {
        title: "Type",
        field: "type",
        width: 6,
    },
];

/// The keys to show at the bottom, for the panel with the focus.
pub fn hints(tab: &Firms) -> &'static str {
    match tab.focus {
        _ if tab.holdings.typing => "Type a name or ticker · Enter done · Esc show all",
        Focus::Search => {
            "Type a firm, a ticker or a company · Enter search · Esc leave · F1-F6 tabs"
        }
        Focus::Results => "q quit · / search · Enter open · w keep · Tab panel · F1-F6 tabs",
        Focus::List => "Enter open · w keep · d remove · D clear all · S save list · / search",
        Focus::Table => "Enter add/remove stock · f filter · S save holdings · r reload · Esc back",
    }
}

/// Firms are on the left, and the holdings of the open one on the right.
pub fn draw(
    frame: &mut Frame,
    shared: &mut Shared,
    tab: &mut Firms,
    symbols: &Symbols,
    area: Rect,
) {
    let [search, side, main] = layout(area);
    let [results, list] = Layout::vertical([Constraint::Fill(1), Constraint::Fill(1)]).areas(side);
    let title = " Search firms by name, or by what they hold ";
    let typing = tab.focus == Focus::Search;
    draw_search(frame, shared, search, title, &tab.search.query, typing);
    let rows = tab.results.iter().map(|firm| ResultRow {
        id: &firm.name,
        details: String::new(),
        title: if is_holder(firm) {
            "holds it"
        } else {
            &firm.region
        },
    });
    let focused = tab.focus == Focus::Results;
    draw_results(
        frame,
        shared,
        results,
        rows,
        &mut tab.results_state,
        focused,
    );
    draw_firms(frame, shared, tab, symbols, list);

    let focused = tab.focus == Focus::Table;
    let name = tab.open_firm().map(|firm| format!(" {} ", firm.name));
    let block = panel(name.unwrap_or(" Holdings ".into()), focused);
    let inner = block.inner(main);
    frame.render_widget(block, main);
    let Some(id) = tab.open.clone() else {
        let hint = if !symbols.has(Source::Sec13f) {
            Source::Sec13f.setup()
        } else if tab.entries.is_empty() {
            "Search for a firm, such as Berkshire Hathaway, or a holding, such as AAPL"
        } else {
            "Press Enter on a firm to see its holdings"
        };
        return draw_message(frame, inner, hint);
    };
    let Some(table) = tab.table(symbols) else {
        let key = (id, ReportKind::FirmHoldings);
        let text = if symbols.reports.is_loading(&key) {
            "Reading the firm's last two reports at the SEC..."
        } else {
            let problem = symbols.reports.problem(&key);
            problem.unwrap_or("Press Enter on the firm to load its holdings")
        };
        let lines = wrap(text, usize::from(inner.width));
        let lines: Vec<Line> = lines.into_iter().map(Line::from).collect();
        frame.render_widget(Paragraph::new(lines).centered().gray(), inner);
        return;
    };
    let lines: Vec<Line> = summary(tab, symbols)
        .into_iter()
        .flat_map(|text| wrap(&text, usize::from(inner.width)))
        .map(|line| Line::from(line).gray())
        .collect();
    let height = lines.len() as u16;
    let [top, body] =
        Layout::vertical([Constraint::Length(height), Constraint::Min(0)]).areas(inner);
    frame.render_widget(Paragraph::new(lines), top);
    draw_holdings(
        frame,
        shared,
        &mut tab.holdings,
        Contents {
            table,
            columns: &COLUMNS,
            symbols,
        },
        focused,
        body,
    );
}

/// The totals above the table.
fn summary(tab: &Firms, symbols: &Symbols) -> [String; 2] {
    let fact = |field| tab.fact(field, symbols);
    let count = |field| value(field, fact(field).unwrap_or_default());
    let total = fact("total_value").unwrap_or_default();
    let mut first = value("total_value", total);
    let before = fact("previous_total_value").and_then(number);
    if let (Some(now), Some(before)) = (number(total), before.filter(|b| *b > 0.0)) {
        first += &format!(" ({:+.1}% in a quarter)", (now / before - 1.0) * 100.0);
    }
    let dates = ["report_date", "filed"].map(|field| fact(field).unwrap_or("?"));
    first += &format!(" on {}, filed {}", dates[0], dates[1]);
    let mut second = format!("{} positions", count("positions"));
    if fact("new_positions").is_some() {
        second += &format!(
            ", {} new, {} sold",
            count("new_positions"),
            count("sold_positions")
        );
    }
    second += &format!(" · top ten {}", count("top_ten_pct"));
    [first, second]
}

/// Lists the firms that were opened or kept.
fn draw_firms(
    frame: &mut Frame,
    shared: &mut Shared,
    tab: &mut Firms,
    symbols: &Symbols,
    area: Rect,
) {
    let focused = tab.focus == Focus::List;
    let block = panel(" Firms ", focused);
    shared.hits.list = block.inner(area);
    let width = usize::from(shared.hits.list.width);
    let selected = tab.list_state.selected().filter(|_| focused);
    let (step, active) = (shared.marquee.step, &mut shared.marquee.active);
    let items = tab.entries.iter().enumerate().map(|(i, entry)| {
        let firm = &entry.symbol;
        let star = if entry.saved { "★ " } else { "  " };
        let key = (firm.id.clone(), ReportKind::FirmHoldings);
        let note = if symbols.reports.is_loading(&key) {
            " loading..."
        } else {
            ""
        };
        let name = if selected == Some(i) {
            marquee(
                &firm.name,
                width.saturating_sub(2 + note.len()),
                step,
                active,
            )
        } else {
            firm.name.clone()
        };
        let mut name = Span::from(name);
        if tab.open.as_ref() == Some(&firm.id) {
            name = name.cyan();
        }
        let star = Span::from(star).yellow();
        ListItem::new(Line::from(vec![star, name, Span::from(note).gray()]))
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
