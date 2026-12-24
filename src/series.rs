//! Pure functions for slicing, scaling and looking up time series.

// chrono: dates and times. `NaiveDate` is a day without a time zone.
use chrono::{Datelike, Months, NaiveDate};
// serde: converts Rust types to and from formats such as JSON. Deriving
// `Serialize` and `Deserialize` on a type writes that code for us.
use serde::{Deserialize, Serialize};

/// One value of a time series, such as an index in a month or a price on a day.
///
/// `derive` writes common abilities for us: `Debug` prints it with `{:?}`,
/// `Clone` and `Copy` duplicate it, and `PartialEq` allows `==`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub date: NaiveDate,
    pub value: f64,
}

/// Position of a date on the x axis, in days.
pub fn date_to_x(date: NaiveDate) -> f64 {
    f64::from(date.num_days_from_ce())
}

/// The opposite of `date_to_x`, to the nearest day. `None` if the number is too
/// large to be a date.
pub fn x_to_date(x: f64) -> Option<NaiveDate> {
    NaiveDate::from_num_days_from_ce_opt(x.round() as i32)
}

/// How far back a plot goes. An enum is a type with a fixed set of values, here
/// one for each button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Range {
    Y1,
    Y2,
    Y5,
    Y10,
    Max,
}

impl Range {
    /// All ranges, in the order of their buttons and of the keys 1 to 5.
    pub const ALL: [Range; 5] = [Range::Y1, Range::Y2, Range::Y5, Range::Y10, Range::Max];

    /// The text on the button. `&'static str` is text that is part of the
    /// program itself, so it can be used for as long as the program runs.
    pub fn label(self) -> &'static str {
        match self {
            Range::Y1 => "1Y",
            Range::Y2 => "2Y",
            Range::Y5 => "5Y",
            Range::Y10 => "10Y",
            Range::Max => "Max",
        }
    }

    /// First date in the range, or `None` when it is unbounded.
    pub fn start(self, today: NaiveDate) -> Option<NaiveDate> {
        let years = match self {
            Range::Y1 => 1,
            Range::Y2 => 2,
            Range::Y5 => 5,
            Range::Y10 => 10,
            Range::Max => return None,
        };
        today.checked_sub_months(Months::new(years * 12))
    }

    /// The part of `points` (sorted by date) that falls in this range.
    /// Returns a slice, which is a view into the same data, so nothing is
    /// copied.
    pub fn slice(self, points: &[Point], today: NaiveDate) -> &[Point] {
        match self.start(today) {
            Some(start) => &points[points.partition_point(|p| p.date < start)..],
            None => points,
        }
    }
}

/// How series with different units share one axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scaling {
    /// Raw if all units are the same, else indexed.
    Auto,
    /// The values as they are.
    Raw,
    /// Each series starts at 100, to compare growth.
    Indexed,
    /// Each series runs from 0 (its lowest value) to 100 (its highest).
    MinMax,
}

impl Scaling {
    /// The scaling that the `s` key goes to. A `match` must cover every value,
    /// so the compiler tells us if we forget a new one here.
    pub fn next(self) -> Self {
        match self {
            Scaling::Auto => Scaling::Raw,
            Scaling::Raw => Scaling::Indexed,
            Scaling::Indexed => Scaling::MinMax,
            Scaling::MinMax => Scaling::Auto,
        }
    }

    /// The name on the screen.
    pub fn label(self) -> &'static str {
        match self {
            Scaling::Auto => "Auto",
            Scaling::Raw => "Raw",
            Scaling::Indexed => "Indexed",
            Scaling::MinMax => "Min-max",
        }
    }
}

/// The scaling that was really used, after resolving `Auto` and fallbacks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Applied {
    /// Values as they are.
    Raw,
    /// Values relative to those on the date `base`, which are 100.
    Indexed { base: NaiveDate },
    /// Values between 0 and 100. `fallback` tells that indexing was wanted, but
    /// did not work for these series.
    MinMax { fallback: bool },
}

/// Scales series for a shared axis. Each input is (points in range, units).
/// Empty series are ignored and give empty output.
/// The result has one list of (x, y) pairs for each series, in the same order.
pub fn scale(series: &[(&[Point], &str)], scaling: Scaling) -> (Applied, Vec<Vec<(f64, f64)>>) {
    let mut units = series
        .iter()
        .filter(|(p, _)| !p.is_empty())
        .map(|(_, u)| *u);
    let same_units = match units.next() {
        Some(first) => units.all(|u| u == first),
        None => true,
    };
    let wanted = match scaling {
        Scaling::Auto if same_units => Scaling::Raw,
        Scaling::Auto => Scaling::Indexed,
        other => other,
    };

    let map = |f: &dyn Fn(usize, f64) -> f64| -> Vec<Vec<(f64, f64)>> {
        series
            .iter()
            .enumerate()
            .map(|(i, (points, _))| {
                points
                    .iter()
                    .map(|p| (date_to_x(p.date), f(i, p.value)))
                    .collect()
            })
            .collect()
    };

    match wanted {
        Scaling::Raw | Scaling::Auto => return (Applied::Raw, map(&|_, v| v)),
        Scaling::Indexed => {
            if let Some((base, values)) = index_bases(series) {
                return (
                    Applied::Indexed { base },
                    map(&|i, v| v / values[i] * 100.0),
                );
            }
        }
        Scaling::MinMax => {}
    }

    let bounds: Vec<(f64, f64)> = series
        .iter()
        .map(|(points, _)| min_max(points.iter().map(|p| p.value)).unwrap_or((0.0, 0.0)))
        .collect();
    let scaled = map(&|i, v| {
        let (lo, hi) = bounds[i];
        if hi > lo {
            (v - lo) / (hi - lo) * 100.0
        } else {
            50.0
        }
    });
    (
        Applied::MinMax {
            fallback: wanted == Scaling::Indexed,
        },
        scaled,
    )
}

/// The first date by which every series has started, and each series' value
/// then (its latest observation at or before that date). `None` if a series
/// has already ended by then, or if a base is not positive.
fn index_bases(series: &[(&[Point], &str)]) -> Option<(NaiveDate, Vec<f64>)> {
    let base = series
        .iter()
        .filter_map(|(p, _)| p.first())
        .map(|p| p.date)
        .max()?;
    let values = series
        .iter()
        .map(|(points, _)| {
            let Some(last) = points.last() else {
                return Some(1.0); // empty: never used
            };
            let value = points[points.partition_point(|p| p.date <= base) - 1].value;
            (last.date >= base && value > 0.0).then_some(value)
        })
        .collect::<Option<Vec<f64>>>()?;
    Some((base, values))
}

/// The lowest and highest value, or `None` if there are none. `impl Iterator`
/// means that it takes any iterator over numbers, whatever made it.
pub fn min_max(values: impl Iterator<Item = f64>) -> Option<(f64, f64)> {
    values.fold(None, |acc, v| match acc {
        None => Some((v, v)),
        Some((lo, hi)) => Some((lo.min(v), hi.max(v))),
    })
}

/// The point closest in time to `x`.
pub fn nearest(points: &[Point], x: f64) -> Option<Point> {
    let after = points.partition_point(|p| date_to_x(p.date) < x);
    let candidates = &points[after.saturating_sub(1)..(after + 1).min(points.len())];
    candidates.iter().copied().min_by(|a, b| {
        let distance = |p: &Point| (date_to_x(p.date) - x).abs();
        distance(a).total_cmp(&distance(b))
    })
}

// Only compiled for `cargo test`, which runs every function marked `#[test]`.
#[cfg(test)]
mod tests {
    use super::*;

    /// A date from text such as "2024-06-15".
    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    /// Makes a series from dates and values.
    fn pts(list: &[(&str, f64)]) -> Vec<Point> {
        list.iter()
            .map(|&(s, value)| Point { date: d(s), value })
            .collect()
    }

    /// Only the y values of what `scale` returns.
    fn ys(points: &[(f64, f64)]) -> Vec<f64> {
        points.iter().map(|p| p.1).collect()
    }

    /// A range of one year includes the same day a year ago, also around 29
    /// February.
    #[test]
    fn range_includes_its_first_day() {
        let p = pts(&[
            ("2023-06-14", 1.0),
            ("2023-06-15", 2.0),
            ("2024-06-15", 3.0),
        ]);
        let today = d("2024-06-15");
        assert_eq!(Range::Y1.slice(&p, today).len(), 2);
        assert_eq!(Range::Max.slice(&p, today).len(), 3);
        assert!(Range::Y1.slice(&p, d("2030-01-01")).is_empty());
        assert_eq!(Range::Y1.start(d("2024-02-29")), Some(d("2023-02-28")));
    }

    /// Auto shows real values for equal units and indexes different ones.
    #[test]
    fn auto_depends_on_units() {
        let a = pts(&[("2020-01-01", 4.0), ("2021-01-01", 8.0)]);
        let b = pts(&[("2020-01-01", 1000.0), ("2021-01-01", 1500.0)]);
        let (applied, out) = scale(&[(&a, "%"), (&b, "%")], Scaling::Auto);
        assert_eq!(applied, Applied::Raw);
        assert_eq!(ys(&out[1]), [1000.0, 1500.0]);

        let (applied, out) = scale(&[(&a, "%"), (&b, "$")], Scaling::Auto);
        assert_eq!(
            applied,
            Applied::Indexed {
                base: d("2020-01-01")
            }
        );
        assert_eq!(ys(&out[0]), [100.0, 200.0]);
        assert_eq!(ys(&out[1]), [100.0, 150.0]);
    }

    /// A series that is still empty must not switch the others to indexed.
    #[test]
    fn series_without_data_do_not_affect_auto() {
        let a = pts(&[("2020-01-01", 4.0)]);
        let (applied, out) = scale(&[(&a, "%"), (&[], "$")], Scaling::Auto);
        assert_eq!(applied, Applied::Raw);
        assert!(out[1].is_empty());
    }

    /// Series that start at different times are 100 where the last one starts.
    #[test]
    fn index_base_is_first_common_date() {
        let a = pts(&[
            ("2020-01-01", 1.0),
            ("2020-06-01", 2.0),
            ("2021-01-01", 4.0),
        ]);
        let b = pts(&[("2020-07-01", 10.0), ("2021-01-01", 20.0)]);
        let (applied, out) = scale(&[(&a, "%"), (&b, "$")], Scaling::Indexed);
        assert_eq!(
            applied,
            Applied::Indexed {
                base: d("2020-07-01")
            }
        );
        assert_eq!(ys(&out[0]), [50.0, 100.0, 200.0]);
        assert_eq!(ys(&out[1]), [100.0, 200.0]);
    }

    /// Indexing divides by the first value, so it needs one above zero, and a
    /// date that the series share.
    #[test]
    fn indexing_falls_back_to_min_max() {
        let normal = pts(&[("2020-01-01", 1.0), ("2021-01-01", 3.0)]);
        let negative = pts(&[("2020-01-01", -1.0), ("2021-01-01", 1.0)]);
        let zero = pts(&[("2020-01-01", 0.0), ("2021-01-01", 1.0)]);
        let later = pts(&[("2022-01-01", 1.0), ("2023-01-01", 2.0)]);
        for other in [&negative, &zero, &later] {
            let (applied, out) = scale(&[(&normal, "a"), (other, "b")], Scaling::Auto);
            assert_eq!(applied, Applied::MinMax { fallback: true });
            assert_eq!(ys(&out[1]), [0.0, 100.0]);
        }
    }

    /// A series that never changes is drawn in the middle, without dividing by
    /// zero.
    #[test]
    fn min_max_centres_flat_series() {
        let flat = pts(&[("2020-01-01", 7.0), ("2021-01-01", 7.0)]);
        let (applied, out) = scale(&[(&flat, "a")], Scaling::MinMax);
        assert_eq!(applied, Applied::MinMax { fallback: false });
        assert_eq!(ys(&out[0]), [50.0, 50.0]);
    }

    /// Finds the closest point, also for dates before the first or after the
    /// last.
    #[test]
    fn nearest_point() {
        let p = pts(&[("2020-01-01", 1.0), ("2020-01-11", 2.0)]);
        let at = |s| nearest(&p, date_to_x(d(s))).unwrap().value;
        assert_eq!(at("2019-01-01"), 1.0);
        assert_eq!(at("2020-01-04"), 1.0);
        assert_eq!(at("2020-01-08"), 2.0);
        assert_eq!(at("2025-01-01"), 2.0);
        assert!(nearest(&[], 0.0).is_none());
    }
}
