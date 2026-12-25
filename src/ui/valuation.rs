//! Draws what belongs to a DCF valuation: the inputs above the report, fair
//! values for other growth and returns, and the form for the inputs.

// ratatui: `Clear` empties an area, so that the form can lie over the rest.
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Position, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Clear, Paragraph},
};

use super::{
    format::{format_compact, format_value},
    widgets::{draw_message, panel, selection_style},
};
use crate::{
    assumptions::Input,
    report::{Period, ReportKind},
    reports::Reports,
    tabs::inputs::InputForm,
    valuation::{CashFrom, Rates, Valued},
};

/// How many points of growth lie between the rows of the table of fair values.
const GROWTH_STEP: f64 = 2.0;
/// How many points of return lie between its columns.
const RETURN_STEP: f64 = 1.0;
/// The rows of that table with its title and header.
pub const VALUES_HEIGHT: u16 = 7;

/// A percentage with at most two decimals.
fn percent(value: f64) -> String {
    format!("{}%", format_value((value * 100.0).round() / 100.0))
}

/// The setting of an input for one company, as text.
fn setting(reports: &Reports, symbol: &str, input: Input) -> String {
    let assumptions = reports.valuations.of(symbol);
    let valued = reports.valued(symbol);
    match input {
        Input::Return => percent(assumptions.required_return()),
        Input::LongGrowth => percent(assumptions.long_growth()),
        Input::Growth => match assumptions.growth.or(valued.map(|v| v.rates.growth)) {
            Some(growth) => percent(growth),
            None => "not known yet".into(),
        },
        Input::CashFlow => match valued.map(|valued| valued.cash_from) {
            Some(CashFrom::Typed) => "your own",
            Some(CashFrom::AverageInstead) => "5-year average, as the last year had none",
            _ if assumptions.use_average => "5-year average margin",
            Some(CashFrom::Quarters) => "last 4 quarters",
            Some(CashFrom::Year) => "last fiscal year",
            _ => "latest",
        }
        .into(),
        Input::Amount => match assumptions.amount {
            Some(amount) => format_compact(amount),
            None => "none".into(),
        },
        Input::SharePay if assumptions.ignore_share_pay => "ignored".into(),
        Input::SharePay => "counted as a cost".into(),
    }
}

/// The setting that some companies share, or that they do not.
fn shared_setting(reports: &Reports, symbols: &[String], input: Input) -> String {
    let mut settings = symbols
        .iter()
        .map(|symbol| setting(reports, symbol, input))
        // When comparing, only the choice matters, and not what it led to.
        .map(|text| match input {
            Input::CashFlow if symbols.len() > 1 && !text.starts_with("5-year average m") => {
                "latest".into()
            }
            _ => text,
        });
    let first = settings.next().unwrap_or_default();
    if settings.all(|other| other == first) {
        first
    } else {
        "differs".into()
    }
}

/// Whether the user changed an input for one of these companies.
fn is_changed(reports: &Reports, symbols: &[String], input: Input) -> bool {
    let changed = |symbol: &String| reports.valuations.of(symbol).is_changed(input);
    symbols.iter().any(changed)
}

/// The currency of a company's reports, unless that is the dollar.
fn currency(reports: &Reports, symbol: &str) -> Option<String> {
    let income = reports.get(&(symbol.to_string(), ReportKind::IncomeStatement))?;
    let currency = income.report.table(Period::Annual).currency()?;
    (currency != "USD").then(|| currency.to_string())
}

/// The inputs as text for above the table, and a warning if there is one.
/// Changed inputs are yellow with a star.
pub fn input_lines(reports: &Reports, symbols: &[String], width: u16) -> Vec<Line<'static>> {
    let mut parts: Vec<(Input, String)> = Vec::new();
    let of = |input| shared_setting(reports, symbols, input);
    parts.push((Input::Return, format!("Return {}", of(Input::Return))));
    if let [symbol] = symbols {
        parts.push((Input::Growth, format!("Growth {}", of(Input::Growth))));
        let later = of(Input::LongGrowth);
        parts.push((Input::LongGrowth, format!("After year 10 {later}")));
        let cash = reports.valued(symbol).and_then(|valued| valued.cash);
        let mut text = cash.map_or("Cash flow".into(), |cash| {
            format!("Cash flow {}", format_compact(cash))
        });
        if let Some(currency) = currency(reports, symbol).filter(|_| cash.is_some()) {
            text += &format!(" {currency}");
        }
        let input = if is_changed(reports, symbols, Input::Amount) {
            Input::Amount
        } else {
            Input::CashFlow
        };
        let from = of(Input::CashFlow);
        let from = from.split(',').next().unwrap_or_default();
        parts.push((input, format!("{text} ({from})")));
    } else {
        let later = of(Input::LongGrowth);
        parts.push((Input::LongGrowth, format!("After year 10 {later}")));
        let cash = of(Input::CashFlow);
        parts.push((Input::CashFlow, format!("Cash flow {cash}")));
    }
    let pay = of(Input::SharePay);
    parts.push((Input::SharePay, format!("Pay in shares {pay}")));

    // Break the line between the parts, and never inside one.
    let mut lines: Vec<Line> = vec![Line::default()];
    for (input, text) in parts {
        let part = if is_changed(reports, symbols, input) {
            Span::from(format!("{text}*")).light_yellow()
        } else {
            Span::from(text).gray()
        };
        let line = lines.last_mut().expect("never empty");
        if line.spans.is_empty() {
            line.push_span(part);
        } else if line.width() + 3 + part.width() <= usize::from(width) {
            line.push_span(Span::from(" · ").dark_gray());
            line.push_span(part);
        } else {
            lines.push(part.into());
        }
    }
    // Companies with the same warning share a line.
    let mut warnings: Vec<(&str, Vec<&str>)> = Vec::new();
    for symbol in symbols {
        let Some(warning) = reports.valued(symbol).and_then(Valued::warning) else {
            continue;
        };
        match warnings.iter_mut().find(|(text, _)| *text == warning) {
            Some((_, others)) => others.push(symbol),
            None => warnings.push((warning, vec![symbol])),
        }
    }
    lines.extend(warnings.into_iter().map(|(text, of)| {
        let text = if symbols.len() == 1 {
            text.to_string()
        } else {
            format!("{}: {text}", of.join(", "))
        };
        Line::from(text).light_red()
    }));
    lines
}

/// A price for a small table: without cents if it is large.
fn price(value: f64) -> String {
    let decimals = if value.abs() < 1000.0 { 2 } else { 0 };
    format!("{value:.decimals$}")
}

/// Draws fair values for growth rates and returns around those in use. Values
/// above the price are green.
pub fn draw_values(frame: &mut Frame, valued: Option<&Valued>, area: Rect) {
    let Some(valued) = valued.filter(|valued| valued.at(valued.rates).is_some()) else {
        return draw_message(frame, area, "There is no fair value to show here");
    };
    let steps = [-2.0, -1.0, 0.0, 1.0, 2.0];
    let label_width = 8;
    let width = usize::from(area.width).saturating_sub(label_width);
    let columns = if width < 5 * 8 {
        &steps[1..4] // a small terminal
    } else {
        &steps[..]
    };
    let cell_width = (width / columns.len()).min(12);
    let mut title = vec![
        Span::from("Fair value").bold().light_cyan(),
        Span::from("  growth ↓  return →"),
    ];
    if let Some(price_now) = valued.price {
        title.push(Span::from(format!("  price {}", price(price_now))));
        title.push(Span::from("  green = above it").light_green());
    }
    let mut lines = vec![Line::from(title)];
    let mut header = format!("{:label_width$}", "");
    for step in columns {
        let rate = valued.rates.required_return + step * RETURN_STEP;
        header += &format!("{:>cell_width$}", percent(rate));
    }
    lines.push(Line::from(header).cyan());
    for down in steps {
        let growth = valued.rates.growth + down * GROWTH_STEP;
        let label = format!("{:<label_width$}", percent(growth));
        let mut spans = vec![Span::from(label).cyan()];
        for across in columns {
            let value = valued.at(Rates {
                growth,
                required_return: valued.rates.required_return + across * RETURN_STEP,
                ..valued.rates
            });
            let text = value.map_or("–".into(), price);
            let is_above = value.zip(valued.price).is_some_and(|(v, p)| v > p);
            let mut style = Style::new();
            if is_above {
                style = style.fg(Color::LightGreen);
            }
            if down == 0.0 && *across == 0.0 {
                style = style.bold().underlined(); // the one in the report
            }
            let blank = cell_width.saturating_sub(text.chars().count());
            spans.push(Span::from(" ".repeat(blank)));
            spans.push(Span::styled(text, style));
        }
        lines.push(Line::from(spans));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

/// Draws the form over everything else.
pub fn draw_form(frame: &mut Frame, reports: &Reports, form: &InputForm) {
    let count = form.inputs.len() as u16;
    let area = frame
        .area()
        .centered(Constraint::Max(76), Constraint::Length(count + 7));
    frame.render_widget(Clear, area);
    let block = panel(format!(" Valuation of {} ", form.symbols.join(", ")), true);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [list, _, result, note, keys, more] = Layout::vertical([
        Constraint::Length(count),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(inner);

    let label_width = 22;
    for (i, (input, row)) in form.inputs.iter().zip(list.rows()).enumerate() {
        let label = format!(" {:label_width$}", input.label());
        let is_selected = i == form.selected;
        let mut line = Line::from(label.clone());
        if is_selected && !form.text.query.is_empty() {
            line.push_span(Span::from(form.text.query.clone()).light_cyan().bold());
            let x = row.x + line.width() as u16;
            frame.set_cursor_position(Position::new(x.min(row.right() - 1), row.y));
        } else {
            let text = shared_setting(reports, &form.symbols, *input);
            let is_changed = is_changed(reports, &form.symbols, *input);
            line.push_span(if is_changed {
                Span::from(text + "*").light_yellow()
            } else {
                Span::from(text)
            });
        }
        if is_selected {
            line = line.style(selection_style(true));
        }
        frame.render_widget(line, row);
    }

    if let [symbol] = &form.symbols[..]
        && let Some(valued) = reports.valued(symbol)
    {
        let mut parts = Vec::new();
        parts.push(match valued.at(valued.rates) {
            Some(value) => format!("Fair value {}", price(value)),
            None => "No fair value".into(),
        });
        parts.extend(valued.price.map(|now| format!("price {}", price(now))));
        frame.render_widget(Line::from(format!(" {}", parts.join(" · "))).bold(), result);
    }
    let text = match &form.message {
        Some(Ok(text)) => Line::from(format!(" {text}")).light_green(),
        Some(Err(text)) => Line::from(format!(" {text}")).light_red(),
        None => Line::from(format!(" {}", form.input().advice())).gray(),
    };
    frame.render_widget(text, note);
    let hints = [
        " Enter accept · ↑↓ move · Backspace default · Esc close",
        " A return for all stocks · * changed",
    ];
    for (text, row) in hints.into_iter().zip([keys, more]) {
        frame.render_widget(Line::from(text).dark_gray(), row);
    }
}
