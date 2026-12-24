//! A set of plotted series and how to show them. Used by FRED and Stocks.

use std::path::Path;

// chrono: dates. ratatui's `KeyCode` tells which key was pressed. serde lets
// `View` be saved in the session file.
use chrono::NaiveDate;
use ratatui::crossterm::event::KeyCode;
use serde::{Deserialize, Serialize};

use crate::{
    api::fred::SeriesMeta,
    app::Shared,
    series::{Point, Range, Scaling},
    store::export::export_csv,
};

/// One chart with all series on top of each other, or one chart for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum View {
    Overlay,
    Separate,
}

/// What the buttons below a plot do. Keys and clicks both go through
/// `Plot::apply`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    SetRange(Range),
    SetView(View),
    CycleScaling,
}

/// How far a download is. Only `Ready` has points, so code cannot use them by
/// mistake before they are there.
#[derive(Debug, PartialEq)]
pub enum Data {
    /// Not requested yet.
    Idle,
    Loading,
    Ready(Vec<Point>),
    Failed,
}

/// One series in a plot, with its data and how it is shown.
pub struct Plotted {
    pub meta: SeriesMeta,
    pub data: Data,
    pub visible: bool,
    /// Index into the palette; fixed for as long as the series is plotted.
    pub color: usize,
    /// Adjusted values to use in the overlay view instead.
    pub adjusted: Option<Vec<Point>>,
}

impl Plotted {
    /// The points as downloaded, or none while there is no data.
    pub fn points(&self) -> &[Point] {
        match &self.data {
            Data::Ready(points) => points,
            _ => &[],
        }
    }

    /// The values to draw in a view.
    pub fn points_in(&self, view: View) -> &[Point] {
        match (&self.adjusted, view) {
            (Some(adjusted), View::Overlay) => adjusted,
            _ => self.points(),
        }
    }
}

/// All series of a plot, and the settings for its range, scaling and view.
pub struct Plot {
    pub series: Vec<Plotted>,
    pub selected_range: Range,
    pub scaling: Scaling,
    pub view: View,
    /// First chart shown in the separate view. Drawing clamps it.
    pub chart_scroll: usize,
    /// Added to the title of the overlay view.
    pub overlay_note: &'static str,
}

// A trait is a set of functions that types can have in common. `Default` is the
// one for a type's starting value: `Plot::default()`.
impl Default for Plot {
    /// Starts with the last ten years in one chart.
    fn default() -> Self {
        Self {
            series: Vec::new(),
            selected_range: Range::Y10,
            scaling: Scaling::Auto,
            view: View::Overlay,
            chart_scroll: 0,
            overlay_note: "",
        }
    }
}

impl Plot {
    /// Changes all settings at once, for a list or a saved session.
    pub fn show_as(&mut self, range: Range, scaling: Scaling, view: View) {
        self.selected_range = range;
        self.scaling = scaling;
        self.view = view;
        self.chart_scroll = 0;
    }

    /// Adds a series, in the first colour that no other series uses.
    pub fn add(&mut self, meta: SeriesMeta, visible: bool, data: Data) {
        let color = (0..)
            .find(|c| self.series.iter().all(|p| p.color != *c))
            .unwrap_or(0);
        self.series.push(Plotted {
            meta,
            data,
            visible,
            color,
            adjusted: None,
        });
    }

    /// The series with this ID, to look at.
    pub fn get(&self, id: &str) -> Option<&Plotted> {
        self.series.iter().find(|p| p.meta.id == id)
    }

    /// The series with this ID, to change. It is apart from `get` because Rust
    /// allows many borrows that only look (`&`), but just one at a time that
    /// changes (`&mut`).
    pub fn get_mut(&mut self, id: &str) -> Option<&mut Plotted> {
        self.series.iter_mut().find(|p| p.meta.id == id)
    }

    /// Whether a series has any values in the chosen range.
    pub fn has_data_in_range(&self, p: &Plotted, today: NaiveDate) -> bool {
        !self.selected_range.slice(p.points(), today).is_empty()
    }

    /// Handles the keys that control the plot. Returns whether it used the key.
    pub fn on_key(&mut self, code: KeyCode, shared: &mut Shared) -> bool {
        match code {
            KeyCode::Char(c @ '1'..='5') => {
                self.apply(
                    Action::SetRange(Range::ALL[c as usize - '1' as usize]),
                    shared,
                );
            }
            KeyCode::Char('v') => {
                let view = if self.view == View::Overlay {
                    View::Separate
                } else {
                    View::Overlay
                };
                self.apply(Action::SetView(view), shared);
            }
            KeyCode::Char('s') => self.apply(Action::CycleScaling, shared),
            KeyCode::Char('e') => shared.status = self.export(shared.today),
            KeyCode::PageUp if self.view == View::Separate => self.scroll(-1),
            KeyCode::PageDown if self.view == View::Separate => self.scroll(1),
            _ => return false,
        }
        true
    }

    /// Does what a button or its key stands for.
    pub fn apply(&mut self, action: Action, shared: &mut Shared) {
        match action {
            Action::SetRange(range) => self.selected_range = range,
            Action::SetView(view) => self.view = view,
            Action::CycleScaling if self.view == View::Separate => {
                shared.status =
                    "Scaling applies to the overlay view; separate charts show real values".into();
            }
            Action::CycleScaling => self.scaling = self.scaling.next(),
        }
    }

    /// Moves up or down by `delta` charts, in the separate view.
    pub fn scroll(&mut self, delta: isize) {
        if self.view == View::Separate {
            self.chart_scroll = self.chart_scroll.saturating_add_signed(delta);
        }
    }

    /// Exports visible series and returns a message about the outcome.
    fn export(&self, today: NaiveDate) -> String {
        let series: Vec<_> = self
            .series
            .iter()
            .filter(|p| p.visible)
            .map(|p| (&p.meta, self.selected_range.slice(p.points(), today)))
            .filter(|(_, points)| !points.is_empty())
            .collect();
        if series.is_empty() {
            return "Nothing to export: no visible data in this range".into();
        }
        let timestamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        match export_csv(Path::new("exports"), &timestamp, &series) {
            Ok(path) => format!("Exported {} series to {}", series.len(), path.display()),
            Err(error) => format!("Export failed: {error:#}"),
        }
    }
}
