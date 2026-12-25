//! Line charts with axes and a mouse crosshair.

// ratatui: a `Canvas` draws lines and points at any coordinates. With
// `Marker::Braille`, each character holds 2 x 4 dots, which makes the lines
// finer.
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::{Color, Style, Stylize},
    symbols::Marker,
    text::Line,
    widgets::canvas::{Canvas, Context, Line as CanvasLine, Points},
};

use super::format::format_tick;
use crate::series::{min_max, x_to_date};

/// Width of the y-axis label column, including one blank column.
pub const GUTTER: u16 = 9;

/// One line of a chart.
pub struct ChartLine<'a> {
    pub color: Color,
    pub points: &'a [(f64, f64)],
    /// Drawn thicker, and on top of the others.
    pub thick: bool,
}

/// Draws lines with axes. If the mouse is in one of the plot's columns and
/// inside `hover_area`, draws a crosshair and returns its x value.
pub fn draw_chart(
    frame: &mut Frame,
    area: Rect,
    lines: &[ChartLine],
    [x0, x1]: [f64; 2],
    mouse: Option<Position>,
    hover_area: Rect,
) -> Option<f64> {
    if area.width <= GUTTER + 2 || area.height < 3 {
        return None;
    }
    let plot = Rect::new(
        area.x + GUTTER,
        area.y,
        area.width - GUTTER,
        area.height - 1,
    );
    let (lo, hi) = min_max(
        lines
            .iter()
            .flat_map(|line| line.points.iter().map(|p| p.1)),
    )?;
    let pad = if hi > lo {
        (hi - lo) * 0.05
    } else {
        (hi.abs() * 0.05).max(1.0)
    };
    let (y0, y1) = (lo - pad, hi + pad);
    let dot_x = (x1 - x0) / f64::from(plot.width * 2);
    let dot_y = (y1 - y0) / f64::from(plot.height * 4);

    let canvas = Canvas::default()
        .marker(Marker::Braille)
        .x_bounds([x0, x1])
        .y_bounds([y0, y1])
        .paint(|ctx| {
            for line in lines.iter().filter(|line| !line.thick) {
                draw_line(ctx, line, 0.0, 0.0);
            }
            // A character has one colour, so in a new layer the thick line
            // replaces what it crosses instead of mixing with it.
            ctx.layer();
            for line in lines.iter().filter(|line| line.thick) {
                // Again one dot to the right and one dot up: thicker both where
                // the line is steep and where it is flat.
                draw_line(ctx, line, 0.0, 0.0);
                draw_line(ctx, line, dot_x, 0.0);
                draw_line(ctx, line, 0.0, dot_y);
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
        let label = Line::from(format_tick(tick, step, largest))
            .gray()
            .right_aligned();
        frame.render_widget(label, Rect::new(area.x, row, GUTTER - 1, 1));
    }

    // X labels, evenly spaced and centred on their dates.
    let format = if x1 - x0 > 12.0 * 365.0 {
        "%Y"
    } else {
        "%b %Y"
    };
    let count = (plot.width / 14).clamp(2, 8);
    let axis_row = plot.bottom();
    for i in 0..count {
        let fraction = f64::from(i) / f64::from(count - 1);
        let Some(date) = x_to_date(x0 + fraction * (x1 - x0)) else {
            continue;
        };
        let label = date.format(format).to_string();
        let width = label.len() as u16;
        let center = plot.x + (fraction * f64::from(plot.width - 1)).round() as u16;
        let left = center
            .saturating_sub(width / 2)
            .clamp(area.x, plot.right().saturating_sub(width));
        frame.render_widget(
            Line::from(label).gray(),
            Rect::new(left, axis_row, width.min(area.width), 1),
        );
    }

    let mouse =
        mouse.filter(|m| hover_area.contains(*m) && (plot.left()..plot.right()).contains(&m.x))?;
    for y in plot.top()..plot.bottom() {
        fill_blank(frame, mouse.x, y, "│", Style::new().fg(Color::Gray));
    }
    let fraction = f64::from(mouse.x - plot.x) / f64::from(plot.width - 1);
    Some(x0 + fraction * (x1 - x0))
}

/// Draws the points of a line and joins them, moved by `dx` and `dy`.
fn draw_line(ctx: &mut Context, line: &ChartLine, dx: f64, dy: f64) {
    if let [(x, y)] = line.points {
        ctx.draw(&Points {
            coords: &[(x + dx, y + dy)],
            color: line.color,
        });
    }
    for pair in line.points.windows(2) {
        ctx.draw(&CanvasLine {
            x1: pair[0].0 + dx,
            y1: pair[0].1 + dy,
            x2: pair[1].0 + dx,
            y2: pair[1].1 + dy,
            color: line.color,
        });
    }
}

/// Writes a symbol unless part of a data line is already there.
fn fill_blank(frame: &mut Frame, x: u16, y: u16, symbol: &str, style: Style) {
    if let Some(cell) = frame.buffer_mut().cell_mut((x, y))
        && matches!(cell.symbol(), " " | "\u{2800}" | "┈")
    {
        cell.set_symbol(symbol).set_style(style);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Axis labels are at steps of 1, 2 or 5, or ten times those, and so on.
    #[test]
    fn ticks_are_round_numbers() {
        assert_eq!(
            nice_ticks(0.0, 10.0, 5),
            (vec![0.0, 2.0, 4.0, 6.0, 8.0, 10.0], 2.0)
        );
    }
}
