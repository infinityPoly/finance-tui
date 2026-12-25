//! The plot area shared by the FRED and Stocks tabs.

// ratatui: areas, colours and styled text. `Color::Rgb` needs a terminal with
// full colour, while the named ones follow the terminal's theme.
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Position, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::Block,
};

use super::{
    chart::{ChartLine, draw_chart},
    format::format_value,
    widgets::{draw_message, panel},
};
use crate::{
    app::Shared,
    plot::{Action, Data, Plot, Plotted, View},
    series::{Applied, Point, Range, date_to_x, nearest, scale, x_to_date},
};

/// The colours of the series. After the last, they start again.
const PALETTE: [Color; 12] = [
    Color::LightCyan,
    Color::LightYellow,
    Color::LightMagenta,
    Color::LightGreen,
    Color::LightRed,
    Color::LightBlue,
    Color::White,
    Color::Rgb(255, 165, 0),
    Color::Rgb(0, 170, 140),
    Color::Rgb(150, 110, 230),
    Color::Rgb(190, 135, 90),
    Color::Rgb(130, 150, 170),
];
/// The same colours, but dark. The other series get these while one stands out.
const FADED: [Color; PALETTE.len()] = [
    Color::Rgb(40, 95, 95),
    Color::Rgb(95, 90, 40),
    Color::Rgb(95, 45, 95),
    Color::Rgb(45, 95, 45),
    Color::Rgb(105, 45, 45),
    Color::Rgb(50, 60, 115),
    Color::Rgb(95, 95, 95),
    Color::Rgb(105, 70, 10),
    Color::Rgb(0, 75, 60),
    Color::Rgb(65, 50, 105),
    Color::Rgb(85, 60, 40),
    Color::Rgb(60, 70, 80),
];
/// Separate charts are never lower than this many rows. Those left over scroll.
const MIN_CHART_HEIGHT: u16 = 7;

/// The colour of a series, the same in the chart and in the list.
pub fn color(p: &Plotted) -> Color {
    PALETTE[p.color % PALETTE.len()]
}

/// How much a series stands out in the plot.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    /// The mouse points at no series, so all look the same.
    Plain,
    /// The mouse points at this one in the list: a thick line.
    Lit,
    /// The mouse points at another one: a dark line.
    Faded,
}

impl Look {
    /// The look of the series at `index`, if the one at `lit` stands out.
    fn of(index: usize, lit: Option<usize>) -> Self {
        match lit {
            None => Self::Plain,
            Some(lit) if lit == index => Self::Lit,
            Some(_) => Self::Faded,
        }
    }

    /// The line to draw for a series with this look.
    fn line<'a>(self, p: &Plotted, points: &'a [(f64, f64)]) -> ChartLine<'a> {
        ChartLine {
            color: match self {
                Self::Faded => FADED[p.color % FADED.len()],
                _ => color(p),
            },
            points,
            thick: self == Self::Lit,
        }
    }
}

/// Returns the values under the mouse, if it is over the overlay plot.
/// `pointed` is the ID of the series that the mouse points at in the list. It
/// stands out from the others. `empty_hint` is shown while nothing is plotted.
pub fn draw_plot_panel(
    frame: &mut Frame,
    shared: &mut Shared,
    plot: &mut Plot,
    area: Rect,
    pointed: Option<&str>,
    empty_hint: &str,
) -> Option<Line<'static>> {
    let (range, today, mouse) = (plot.selected_range, shared.today, shared.mouse);
    let visible: Vec<(&Plotted, &[Point])> = plot
        .series
        .iter()
        .filter(|p| p.visible && matches!(p.data, Data::Ready(_)))
        .map(|p| (p, range.slice(p.points_in(plot.view), today)))
        .collect();

    // A hidden series has no line that could stand out.
    let lit = visible
        .iter()
        .position(|(p, points)| pointed == Some(p.meta.id.as_str()) && !points.is_empty());

    let has_data = visible.iter().any(|(_, points)| !points.is_empty());
    let inner = Block::bordered().inner(area);
    let [charts, button_row] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(inner);

    let mut title = format!(" {} ", range.label());
    let mut readout = None;
    if !has_data {
        let text = if plot
            .series
            .iter()
            .any(|p| p.visible && matches!(p.data, Data::Loading))
        {
            "Loading..."
        } else if visible.is_empty() {
            empty_hint
        } else {
            "No data in this range"
        };
        draw_message(frame, charts, text);
    } else {
        let end = visible
            .iter()
            .filter_map(|(_, p)| p.last())
            .map(|p| p.date)
            .max()
            .unwrap_or(today);
        let start = range
            .start(today)
            .or_else(|| {
                visible
                    .iter()
                    .filter_map(|(_, p)| p.first())
                    .map(|p| p.date)
                    .min()
            })
            .unwrap_or(today);
        let (x0, x1) = (date_to_x(start), date_to_x(end.max(today)));
        let x_bounds = [x0, x1.max(x0 + 1.0)];

        match plot.view {
            View::Overlay => {
                let inputs: Vec<_> = visible
                    .iter()
                    .map(|(p, points)| (*points, p.meta.units.as_str()))
                    .collect();
                let (applied, scaled) = scale(&inputs, plot.scaling);
                title = format!(
                    " {} · {}{} ",
                    range.label(),
                    describe_scaling(applied, &visible),
                    plot.overlay_note
                );
                let lines: Vec<_> = visible
                    .iter()
                    .zip(&scaled)
                    .enumerate()
                    .map(|(i, ((p, _), points))| Look::of(i, lit).line(p, points))
                    .collect();
                let hover = draw_chart(frame, charts, &lines, x_bounds, mouse, charts);
                readout = hover.map(|x| overlay_readout(x, &visible));
            }
            View::Separate => {
                let per_page =
                    usize::from((charts.height / MIN_CHART_HEIGHT).max(1)).min(visible.len());
                plot.chart_scroll = plot.chart_scroll.min(visible.len() - per_page);
                let mut first = plot.chart_scroll;
                if let Some(lit) = lit {
                    // Bring its chart into view. `chart_scroll` stays as it is,
                    // so the page comes back when the mouse leaves the list.
                    first = first.clamp((lit + 1).saturating_sub(per_page), lit);
                }
                title = if per_page < visible.len() {
                    format!(
                        " {} · charts {}-{} of {} (PgUp/PgDn) ",
                        range.label(),
                        first + 1,
                        first + per_page,
                        visible.len()
                    )
                } else {
                    format!(" {} · separate charts ", range.label())
                };
                let areas = Layout::vertical(vec![Constraint::Fill(1); per_page]).split(charts);
                for (i, &chart) in (first..).zip(areas.iter()) {
                    let look = Look::of(i, lit);
                    draw_separate(frame, chart, visible[i], look, x_bounds, mouse, charts);
                }
            }
        }
    }

    frame.render_widget(panel(title, false), area);
    shared.hits.plot = charts;
    draw_buttons(frame, shared, plot, button_row);
    readout
}

/// Says in the title what the values on the axis mean.
fn describe_scaling(applied: Applied, visible: &[(&Plotted, &[Point])]) -> String {
    match applied {
        Applied::Raw => {
            let mut units: Vec<&str> = visible
                .iter()
                .filter(|(_, p)| !p.is_empty())
                .map(|(p, _)| p.meta.units.as_str())
                .collect();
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

/// The date under the mouse, and the value of each series nearest to it.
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

/// Draws one series in a chart of its own, with its latest value above it, or
/// the one under the mouse. All charts show the crosshair, as they share
/// `hover_area`.
fn draw_separate(
    frame: &mut Frame,
    area: Rect,
    (p, points): (&Plotted, &[Point]),
    look: Look,
    x_bounds: [f64; 2],
    mouse: Option<Position>,
    hover_area: Rect,
) {
    let [title, chart] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
    let xy: Vec<_> = points
        .iter()
        .map(|p| (date_to_x(p.date), p.value))
        .collect();
    let mut spans = vec![
        Span::from(p.meta.id.clone()).fg(color(p)).bold(),
        Span::from(format!("  {}", p.meta.units)).gray(),
        Span::from(format!("  {}", p.meta.title)),
    ];
    if points.is_empty() {
        spans.push(Span::from("  no data in this range").dark_gray());
    } else {
        let hover = draw_chart(
            frame,
            chart,
            &[look.line(p, &xy)],
            x_bounds,
            mouse,
            hover_area,
        );
        // Show the value under the crosshair, or else the latest one.
        let shown = hover
            .and_then(|x| nearest(points, x))
            .or(points.last().copied());
        if let Some(point) = shown {
            // Put the value first: long units would push it out of sight.
            spans.insert(
                1,
                Span::from(format!("  {}  {}", format_value(point.value), point.date)),
            );
        }
    }
    if look == Look::Faded {
        spans = spans.into_iter().map(Stylize::dark_gray).collect();
    }
    frame.render_widget(Line::from(spans), title);
}

/// Draws the buttons below a plot, and notes where they are for the mouse.
fn draw_buttons(frame: &mut Frame, shared: &mut Shared, plot: &Plot, area: Rect) {
    let mut buttons: Vec<(String, bool, Action, bool)> = Range::ALL
        .iter()
        .map(|&r| {
            (
                format!(" {} ", r.label()),
                r == plot.selected_range,
                Action::SetRange(r),
                false,
            )
        })
        .collect();
    let overlay = plot.view == View::Overlay;
    buttons.push((
        " Overlay ".into(),
        overlay,
        Action::SetView(View::Overlay),
        true,
    ));
    buttons.push((
        " Separate ".into(),
        !overlay,
        Action::SetView(View::Separate),
        false,
    ));
    if overlay {
        buttons.push((
            format!(" Scale: {} ", plot.scaling.label()),
            false,
            Action::CycleScaling,
            true,
        ));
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
        shared.hits.buttons.push((rect, action));
        x += width + 1;
    }
}
