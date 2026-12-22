//! Drawing. Also records where things are, for mouse hit testing.

use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Layout, Position, Rect},
    style::{Color, Modifier, Style, Stylize},
    symbols::Marker,
    text::{Line, Span},
    widgets::{
        Block, List, ListItem, Paragraph,
        canvas::{Canvas, Line as CanvasLine, Points},
    },
};

use crate::{
    app::{Action, App, Data, Focus, Hits, Plotted, View},
    series::{Applied, Point, Range, date_to_x, min_max, nearest, scale, x_to_date},
};

const PALETTE: [Color; 8] = [
    Color::LightCyan,
    Color::LightYellow,
    Color::LightMagenta,
    Color::LightGreen,
    Color::LightRed,
    Color::LightBlue,
    Color::White,
    Color::Rgb(255, 165, 0),
];
const MIN_WIDTH: u16 = 60;
const MIN_HEIGHT: u16 = 16;
const MIN_CHART_HEIGHT: u16 = 7;
/// Width of the y-axis label column, including one blank column.
const GUTTER: u16 = 9;

fn color(p: &Plotted) -> Color {
    PALETTE[p.color % PALETTE.len()]
}

pub fn draw(frame: &mut Frame, app: &mut App) {
    app.hits = Hits::default();
    app.marquee.active = false;
    let area = frame.area();
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        let text = format!("Please enlarge the terminal to at least {MIN_WIDTH}x{MIN_HEIGHT}");
        frame.render_widget(Paragraph::new(text), area);
        return;
    }
    let [search, body, status, hints] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(0),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);
    let side_width = (area.width * 3 / 10).clamp(24, 44);
    let [side, plot] = Layout::horizontal([Constraint::Length(side_width), Constraint::Min(0)]).areas(body);
    let plotted_height = (app.plotted.len() as u16 + 2).clamp(4, side.height / 2);
    let [results, plotted] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(plotted_height)]).areas(side);

    draw_search(frame, app, search);
    draw_results(frame, app, results);
    draw_plotted(frame, app, plotted);
    let readout = draw_plot_panel(frame, app, plot);
    frame.render_widget(readout.unwrap_or_else(|| Line::from(app.status.as_str())), status);
    frame.render_widget(Line::from(hint_text(app)).dark_gray(), hints);
}

fn hint_text(app: &App) -> &'static str {
    match app.focus {
        Focus::Search => "Enter search · Esc leave search · Ctrl+U clear · Ctrl+C quit",
        Focus::Results => "q quit · / search · Enter add · Tab panel · 1-5 range · v view · s scale · e csv",
        Focus::Plotted => "q quit · / search · Enter hide · d remove · Tab panel · 1-5 range · v view · e csv",
    }
}

fn panel(title: impl Into<Line<'static>>, focused: bool) -> Block<'static> {
    let border = if focused { Color::Cyan } else { Color::DarkGray };
    Block::bordered().title(title).border_style(Style::new().fg(border))
}

fn draw_search(frame: &mut Frame, app: &mut App, area: Rect) {
    let focused = app.focus == Focus::Search;
    let block = panel(" Search FRED ", focused);
    let inner = block.inner(area);
    let text = Line::from(app.query.as_str());
    // Keep the end of a long query in view, with room for the cursor.
    let width = text.width() as u16;
    let scroll = (width + 1).saturating_sub(inner.width);
    frame.render_widget(Paragraph::new(text).scroll((0, scroll)).block(block), area);
    if focused {
        frame.set_cursor_position(Position::new(inner.x + width - scroll, inner.y));
    }
    app.hits.search = area;
}

fn selection_style(focused: bool) -> Style {
    if focused { Style::new().bg(Color::DarkGray).add_modifier(Modifier::BOLD) } else { Style::new() }
}

/// Steps to hold still before scrolling, so the start can be read.
const MARQUEE_PAUSE: usize = 8;
const MARQUEE_GAP: &str = "   •   ";

/// Text that is too wide scrolls round like a signboard.
/// Sets `active` if it needs to scroll.
fn marquee(text: &str, width: usize, step: usize, active: &mut bool) -> String {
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

fn draw_results(frame: &mut Frame, app: &mut App, area: Rect) {
    let focused = app.focus == Focus::Results;
    let block = panel(" Results ", focused);
    app.hits.results = block.inner(area);
    let width = usize::from(app.hits.results.width);
    let selected = app.results_state.selected().filter(|_| focused);
    let (step, active) = (app.marquee.step, &mut app.marquee.active);
    let items = app.results.iter().enumerate().map(|(i, s)| {
        let mut fit = |text: &str, width: usize| {
            if selected == Some(i) { marquee(text, width, step, active) } else { text.to_string() }
        };
        let details = format!("{} · {}", s.frequency_short, s.units_short);
        ListItem::new(vec![
            Line::from(vec![
                Span::from(s.id.clone()).cyan(),
                Span::from(format!("  {}", fit(&details, width.saturating_sub(s.id.len() + 2)))).gray(),
            ]),
            Line::from(format!("  {}", fit(&s.title, width.saturating_sub(2)))),
        ])
    });
    let list = List::new(items).block(block).highlight_style(selection_style(focused));
    frame.render_stateful_widget(list, area, &mut app.results_state);
}

fn draw_plotted(frame: &mut Frame, app: &mut App, area: Rect) {
    let focused = app.focus == Focus::Plotted;
    let block = panel(" Plotted ", focused);
    app.hits.plotted = block.inner(area);
    let width = usize::from(app.hits.plotted.width);
    let selected = app.plotted_state.selected().filter(|_| focused);
    let (step, active) = (app.marquee.step, &mut app.marquee.active);
    let items = app.plotted.iter().enumerate().map(|(i, p)| {
        let note = match &p.data {
            Data::Loading => " loading...",
            Data::Failed => " failed",
            Data::Ready(_) if !p.visible => " hidden",
            Data::Ready(points) if app.range.slice(points, app.today).is_empty() => " no data",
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
    let list = List::new(items).block(block).highlight_style(selection_style(focused));
    frame.render_stateful_widget(list, area, &mut app.plotted_state);
}

/// Returns the values under the mouse, if it is over the overlay plot.
fn draw_plot_panel(frame: &mut Frame, app: &mut App, area: Rect) -> Option<Line<'static>> {
    let visible: Vec<(&Plotted, &[Point])> = app
        .plotted
        .iter()
        .filter(|p| p.visible && matches!(p.data, Data::Ready(_)))
        .map(|p| (p, app.range.slice(p.points(), app.today)))
        .collect();

    let has_data = visible.iter().any(|(_, points)| !points.is_empty());
    let inner = Block::bordered().inner(area);
    let [charts, button_row] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(inner);

    let mut title = format!(" {} ", app.range.label());
    let mut readout = None;
    if !has_data {
        let text = if app.plotted.iter().any(|p| p.visible && matches!(p.data, Data::Loading)) {
            "Loading..."
        } else if visible.is_empty() {
            "Search for a series and press Enter on a result to plot it"
        } else {
            "No data in this range"
        };
        let [middle] = Layout::vertical([Constraint::Length(1)])
            .flex(ratatui::layout::Flex::Center)
            .areas(charts);
        frame.render_widget(Paragraph::new(text).alignment(Alignment::Center).gray(), middle);
    } else {
        let end = visible.iter().filter_map(|(_, p)| p.last()).map(|p| p.date).max().unwrap_or(app.today);
        let start = app
            .range
            .start(app.today)
            .or_else(|| visible.iter().filter_map(|(_, p)| p.first()).map(|p| p.date).min())
            .unwrap_or(app.today);
        let (x0, x1) = (date_to_x(start), date_to_x(end.max(app.today)));
        let x_bounds = [x0, x1.max(x0 + 1.0)];

        match app.view {
            View::Overlay => {
                let inputs: Vec<_> = visible.iter().map(|(p, points)| (*points, p.meta.units.as_str())).collect();
                let (applied, scaled) = scale(&inputs, app.scaling);
                title = format!(" {} · {} ", app.range.label(), describe_scaling(applied, &visible));
                let lines: Vec<_> = visible
                    .iter()
                    .zip(&scaled)
                    .map(|((p, _), points)| (color(p), points.as_slice()))
                    .collect();
                let hover = draw_chart(frame, charts, &lines, x_bounds, app.mouse, charts);
                readout = hover.map(|x| overlay_readout(x, &visible));
            }
            View::Separate => {
                let per_page = usize::from((charts.height / MIN_CHART_HEIGHT).max(1)).min(visible.len());
                app.chart_scroll = app.chart_scroll.min(visible.len() - per_page);
                let first = app.chart_scroll;
                title = if per_page < visible.len() {
                    format!(
                        " {} · charts {}-{} of {} (PgUp/PgDn) ",
                        app.range.label(),
                        first + 1,
                        first + per_page,
                        visible.len()
                    )
                } else {
                    format!(" {} · separate charts ", app.range.label())
                };
                let areas = Layout::vertical(vec![Constraint::Fill(1); per_page]).split(charts);
                for ((p, points), &chart) in visible[first..].iter().zip(areas.iter()) {
                    draw_separate(frame, chart, p, points, x_bounds, app.mouse, charts);
                }
            }
        }
    }

    frame.render_widget(panel(title, false), area);
    app.hits.plot = charts;
    draw_buttons(frame, app, button_row);
    readout
}

fn describe_scaling(applied: Applied, visible: &[(&Plotted, &[Point])]) -> String {
    match applied {
        Applied::Raw => {
            let mut units: Vec<&str> =
                visible.iter().filter(|(_, p)| !p.is_empty()).map(|(p, _)| p.meta.units.as_str()).collect();
            units.dedup();
            match units[..] {
                [unit] => unit.to_string(),
                _ => "Raw values, mixed units".into(),
            }
        }
        Applied::Indexed { base } => format!("Indexed ({} = 100)", base.format("%b %Y")),
        Applied::MinMax { fallback: false } => "Min-max (0-100% of each range)".into(),
        Applied::MinMax { fallback: true } => "Min-max (these series can't be indexed)".into(),
    }
}

fn overlay_readout(x: f64, visible: &[(&Plotted, &[Point])]) -> Line<'static> {
    let date = x_to_date(x).map_or(String::new(), |d| d.to_string());
    let mut spans = vec![Span::from(date).bold()];
    for (p, points) in visible {
        if let Some(point) = nearest(points, x) {
            let text = format!("  {} {}", p.meta.id, format_value(point.value));
            spans.push(Span::from(text).fg(color(p)));
        }
    }
    Line::from(spans)
}

fn draw_separate(
    frame: &mut Frame,
    area: Rect,
    p: &Plotted,
    points: &[Point],
    x_bounds: [f64; 2],
    mouse: Option<Position>,
    hover_area: Rect,
) {
    let [title, chart] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
    let xy: Vec<_> = points.iter().map(|p| (date_to_x(p.date), p.value)).collect();
    let mut spans = vec![
        Span::from(p.meta.id.clone()).fg(color(p)).bold(),
        Span::from(format!("  {}", p.meta.units)).gray(),
        Span::from(format!("  {}", p.meta.title)),
    ];
    if points.is_empty() {
        spans.push(Span::from("  no data in this range").dark_gray());
    } else {
        let hover = draw_chart(frame, chart, &[(color(p), &xy)], x_bounds, mouse, hover_area);
        // Show the value under the crosshair, or else the latest one.
        let shown = hover.and_then(|x| nearest(points, x)).or(points.last().copied());
        if let Some(point) = shown {
            // Put the value first: long units would push it out of sight.
            spans.insert(1, Span::from(format!("  {}  {}", format_value(point.value), point.date)));
        }
    }
    frame.render_widget(Line::from(spans), title);
}

/// Draws lines with axes. If the mouse is in one of the plot's columns and
/// inside `hover_area`, draws a crosshair and returns its x value.
fn draw_chart(
    frame: &mut Frame,
    area: Rect,
    lines: &[(Color, &[(f64, f64)])],
    [x0, x1]: [f64; 2],
    mouse: Option<Position>,
    hover_area: Rect,
) -> Option<f64> {
    if area.width <= GUTTER + 2 || area.height < 3 {
        return None;
    }
    let plot = Rect::new(area.x + GUTTER, area.y, area.width - GUTTER, area.height - 1);
    let (lo, hi) = min_max(lines.iter().flat_map(|(_, points)| points.iter().map(|p| p.1)))?;
    let pad = if hi > lo { (hi - lo) * 0.05 } else { (hi.abs() * 0.05).max(1.0) };
    let (y0, y1) = (lo - pad, hi + pad);

    let canvas = Canvas::default().marker(Marker::Braille).x_bounds([x0, x1]).y_bounds([y0, y1]).paint(|ctx| {
        for (color, points) in lines {
            if let [point] = points {
                ctx.draw(&Points { coords: &[*point], color: *color });
            }
            for pair in points.windows(2) {
                ctx.draw(&CanvasLine { x1: pair[0].0, y1: pair[0].1, x2: pair[1].0, y2: pair[1].1, color: *color });
            }
        }
    });
    frame.render_widget(canvas, plot);

    // Grid lines and y labels.
    let (ticks, step) = nice_ticks(y0, y1, usize::from(plot.height / 3).clamp(2, 8));
    let dim = Style::new().fg(Color::DarkGray);
    let largest = ticks.iter().fold(step, |max, t| max.max(t.abs()));
    for tick in ticks {
        let row = plot.y + ((y1 - tick) / (y1 - y0) * f64::from(plot.height - 1)).round() as u16;
        for x in plot.left()..plot.right() {
            fill_blank(frame, x, row, "┈", dim);
        }
        let label = Line::from(format_tick(tick, step, largest)).gray().right_aligned();
        frame.render_widget(label, Rect::new(area.x, row, GUTTER - 1, 1));
    }

    // X labels, evenly spaced and centred on their dates.
    let format = if x1 - x0 > 12.0 * 365.0 { "%Y" } else { "%b %Y" };
    let count = (plot.width / 14).clamp(2, 8);
    let axis_row = plot.bottom();
    for i in 0..count {
        let fraction = f64::from(i) / f64::from(count - 1);
        let Some(date) = x_to_date(x0 + fraction * (x1 - x0)) else { continue };
        let label = date.format(format).to_string();
        let width = label.len() as u16;
        let center = plot.x + (fraction * f64::from(plot.width - 1)).round() as u16;
        let left = center.saturating_sub(width / 2).clamp(area.x, plot.right().saturating_sub(width));
        frame.render_widget(Line::from(label).gray(), Rect::new(left, axis_row, width.min(area.width), 1));
    }

    let mouse = mouse.filter(|m| hover_area.contains(*m) && (plot.left()..plot.right()).contains(&m.x))?;
    for y in plot.top()..plot.bottom() {
        fill_blank(frame, mouse.x, y, "│", Style::new().fg(Color::Gray));
    }
    let fraction = f64::from(mouse.x - plot.x) / f64::from(plot.width - 1);
    Some(x0 + fraction * (x1 - x0))
}

/// Writes a symbol unless part of a data line is already there.
fn fill_blank(frame: &mut Frame, x: u16, y: u16, symbol: &str, style: Style) {
    if let Some(cell) = frame.buffer_mut().cell_mut((x, y))
        && matches!(cell.symbol(), " " | "\u{2800}" | "┈")
    {
        cell.set_symbol(symbol).set_style(style);
    }
}

fn draw_buttons(frame: &mut Frame, app: &mut App, area: Rect) {
    let mut buttons: Vec<(String, bool, Action, bool)> = Range::ALL
        .iter()
        .map(|&r| (format!(" {} ", r.label()), r == app.range, Action::SetRange(r), false))
        .collect();
    let overlay = app.view == View::Overlay;
    buttons.push((" Overlay ".into(), overlay, Action::SetView(View::Overlay), true));
    buttons.push((" Separate ".into(), !overlay, Action::SetView(View::Separate), false));
    if overlay {
        buttons.push((format!(" Scale: {} ", app.scaling.label()), false, Action::CycleScaling, true));
    }
    let mut x = area.x;
    for (label, active, action, starts_group) in buttons {
        x += u16::from(starts_group);
        let width = label.len() as u16;
        if x + width > area.right() {
            break; // no room; the keyboard shortcuts still work
        }
        let style = if active {
            Style::new().fg(Color::Black).bg(Color::Cyan)
        } else {
            Style::new().fg(Color::Gray).bg(Color::Rgb(50, 50, 50))
        };
        let rect = Rect::new(x, area.y, width, 1);
        frame.render_widget(Span::styled(label, style), rect);
        app.hits.buttons.push((rect, action));
        x += width + 1;
    }
}

/// Round tick values within the bounds, and the step between them.
fn nice_ticks(lo: f64, hi: f64, target: usize) -> (Vec<f64>, f64) {
    let rough = (hi - lo) / target as f64;
    let magnitude = 10f64.powf(rough.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * magnitude)
        .find(|s| *s >= rough)
        .unwrap_or(10.0 * magnitude);
    let first = (lo / step).ceil() as i64;
    let last = (hi / step).floor() as i64;
    ((first..=last).map(|i| i as f64 * step).collect(), step)
}

/// `largest` picks the suffix, so that all labels on an axis share it.
fn format_tick(value: f64, step: f64, largest: f64) -> String {
    let (divisor, suffix) = match largest {
        v if v >= 1e12 => (1e12, "T"),
        v if v >= 1e9 => (1e9, "B"),
        v if v >= 1e6 => (1e6, "M"),
        v if v >= 1e4 => (1e3, "K"),
        _ => (1.0, ""),
    };
    let decimals = (-(step / divisor).log10().floor()).clamp(0.0, 4.0) as usize;
    format!("{:.decimals$}{suffix}", value / divisor)
}

/// Full value with thousands separators and up to 4 decimals.
fn format_value(value: f64) -> String {
    let text = format!("{:.4}", value.abs());
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let mut out = String::new();
    if value < 0.0 {
        out.push('-');
    }
    for (i, digit) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    let fraction = fraction.trim_end_matches('0');
    if !fraction.is_empty() {
        out.push('.');
        out.push_str(fraction);
    }
    out
}

#[cfg(test)]
mod tests {
    use ratatui::{
        Terminal,
        backend::TestBackend,
        crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind},
    };

    use super::*;
    use crate::app::tests::{app_with, meta};

    fn render(app: &mut App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| draw(frame, app)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect::<String>() + "\n")
            .collect()
    }

    fn mouse(app: &mut App, kind: MouseEventKind, x: u16, y: u16) {
        app.on_mouse(MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE });
    }

    const A: (&str, &str, &[f64]) = ("AAA", "Percent", &[4.0, 6.0, 5.0, 8.0, 7.0]);
    const B: (&str, &str, &[f64]) = ("BBB", "Dollars", &[1000.0, 1200.0, 1500.0, 1400.0, 2000.0]);

    #[test]
    fn empty_and_tiny() {
        let (mut app, _rx) = app_with(&[]);
        assert!(render(&mut app, 100, 30).contains("Search for a series"));
        assert!(render(&mut app, 30, 5).contains("Please enlarge"));
        for (w, h) in [(1, 1), (60, 16), (61, 17), (300, 100)] {
            render(&mut app, w, h);
        }
    }

    #[test]
    fn overlay_names_the_scaling() {
        let (mut app, _rx) = app_with(&[A, B]);
        assert!(render(&mut app, 120, 30).contains("Indexed (Jan 2020 = 100)"));
        app.plotted[1].visible = false;
        let text = render(&mut app, 120, 30);
        assert!(text.contains("10Y · Percent"));
        assert!(text.contains("BBB hidden"));
    }

    #[test]
    fn separate_shows_units_and_scrolls() {
        let (mut app, _rx) = app_with(&[A, B]);
        app.view = View::Separate;
        let text = render(&mut app, 120, 30);
        assert!(text.contains("AAA  7  2024-01-01  Percent"), "{text}");
        assert!(text.contains("BBB  2,000  2024-01-01  Dollars"), "{text}");

        app.chart_scroll = 99;
        let text = render(&mut app, 120, 18);
        assert!(text.contains("charts 2-2 of 2"), "{text}");
        assert!(!text.contains("AAA  7"));
        assert_eq!(app.chart_scroll, 1);
    }

    #[test]
    fn range_without_data() {
        let (mut app, _rx) = app_with(&[A]);
        app.today = "2040-01-01".parse().unwrap();
        for view in [View::Overlay, View::Separate] {
            app.view = view;
            let text = render(&mut app, 120, 30);
            assert!(text.contains("No data in this range"));
            assert!(text.contains("AAA no data"));
        }
    }

    #[test]
    fn hover_reads_values_at_the_edges() {
        let (mut app, _rx) = app_with(&[A, B]);
        app.range = Range::Max;
        render(&mut app, 120, 30);
        let plot = app.hits.plot;
        mouse(&mut app, MouseEventKind::Moved, plot.x + GUTTER, plot.y + 3);
        assert!(render(&mut app, 120, 30).contains("2020-01-01  AAA 4  BBB 1,000"));
        mouse(&mut app, MouseEventKind::Moved, plot.right() - 1, plot.y + 3);
        assert!(render(&mut app, 120, 30).contains("2024-06-01  AAA 7  BBB 2,000"));
    }

    #[test]
    fn clicks_hit_what_is_drawn() {
        let (mut app, _rx) = app_with(&[A, B]);
        app.results = (0..40).map(|i| meta(&format!("R{i}"), "%")).collect();
        app.results_state.select(Some(30)); // scrolled down
        let text = render(&mut app, 120, 30);
        let find = |text: &str, needle: &str| {
            let (y, line) = text.lines().enumerate().find(|(_, l)| l.contains(needle)).unwrap();
            let x = line[..line.find(needle).unwrap()].chars().count();
            (x as u16, y as u16)
        };
        let down = MouseEventKind::Down(MouseButton::Left);

        let (x, y) = find(&text, "Separate");
        mouse(&mut app, down, x, y);
        assert_eq!(app.view, View::Separate);
        let (x, y) = find(&text, " 2Y ");
        mouse(&mut app, down, x, y);
        assert_eq!(app.range, Range::Y2);
        let (x, y) = find(&text, "● BBB");
        mouse(&mut app, down, x, y);
        assert!(!app.plotted[1].visible);
        let (x, y) = find(&text, "R29 title"); // second row of the item
        mouse(&mut app, down, x, y);
        assert_eq!(app.plotted.last().unwrap().meta.id, "R29");
    }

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

    #[test]
    fn number_formats() {
        assert_eq!(format_value(-1234567.5), "-1,234,567.5");
        assert_eq!(format_value(0.25), "0.25");
        assert_eq!(format_tick(5000.0, 5000.0, 25000.0), "5K");
        assert_eq!(format_tick(12500.0, 500.0, 12500.0), "12.5K");
        assert_eq!(format_tick(4.5, 0.5, 5.0), "4.5");
        assert_eq!(nice_ticks(0.0, 10.0, 5), (vec![0.0, 2.0, 4.0, 6.0, 8.0, 10.0], 2.0));
    }
}
