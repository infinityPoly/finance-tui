//! Adjusting old figures for later stock splits.
//!
//! Figures from the SEC are as filed, so they include the splits up to their
//! filing date. Prices and dividends are as they were at the time.

use chrono::NaiveDate;

use crate::{
    report::{CONSTANT_FIELDS, ReportKind, Table, number},
    series::Point,
};

/// A day on which a company changed its number of shares, such as 4 for 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Split {
    /// The first day at the new share count.
    pub date: NaiveDate,
    /// New shares per old share.
    pub factor: f64,
}

impl Split {
    /// Tiingo also lists price adjustments for spin-offs, such as
    /// IBM's 1.046 in 2021. Those leave the number of shares alone. Real
    /// splits and stock dividends are simple fractions.
    fn changes_share_count(&self) -> bool {
        // Reverse splits can be 1:50 and beyond.
        let old_per_new = (1.0 / self.factor).round();
        if old_per_new >= 2.0 && (1.0 - self.factor * old_per_new).abs() < 0.00006 * old_per_new {
            return true;
        }
        (1..=20).any(|denominator| {
            let numerator = self.factor * f64::from(denominator);
            // Factors have four decimals, so 1:15 is 0.0667.
            numerator.round() >= 1.0
                && (numerator - numerator.round()).abs() < 0.0006 * f64::from(denominator)
        })
    }
}

/// Reads the splits from a report's table. Rows that cannot be read are left
/// out: `filter_map` keeps only the `Some` results.
pub fn from_table(table: &Table) -> Vec<Split> {
    let rows = table.rows.iter();
    rows.filter_map(|row| {
        let factor = number(row.get(1)?).filter(|f| *f > 0.0)?;
        Some(Split {
            date: row[0].parse().ok()?,
            factor,
        })
    })
    .collect()
}

/// Divide an old price by this to compare it with today's.
fn price_factor(splits: &[Split], date: NaiveDate) -> f64 {
    splits
        .iter()
        .filter(|s| s.date > date)
        .map(|s| s.factor)
        .product()
}

/// How many of today's shares one share on `date` has become.
pub fn share_factor(splits: &[Split], date: NaiveDate) -> f64 {
    let real = splits.iter().filter(|s| s.changes_share_count());
    real.filter(|s| s.date > date).map(|s| s.factor).product()
}

/// Prices as if all splits had happened already, so that a split does not look
/// like a crash.
pub fn adjust_prices(points: &[Point], splits: &[Split]) -> Vec<Point> {
    let adjust = |p: &Point| Point {
        date: p.date,
        value: p.value / price_factor(splits, p.date),
    };
    points.iter().map(adjust).collect()
}

/// A copy of a report's table with its per-share figures or share counts in
/// today's shares. Other kinds of report are returned as they are.
pub fn adjust_table(kind: ReportKind, table: &Table, splits: &[Split]) -> Table {
    let mut table = table.clone();
    let columns: Vec<usize> = (1..table.columns.len())
        .filter(|&c| needs_adjusting(kind, &table.columns[c]))
        .collect();
    let filed = table.columns.iter().position(|c| c == "filed");
    for row in &mut table.rows {
        let filed = filed.and_then(|c| row[c].parse().ok());
        let Some(date) = filed.or_else(|| row[0].parse().ok()) else {
            continue;
        };
        let factor = share_factor(splits, date);
        for &c in &columns {
            if let Some(value) = number(&row[c]).filter(|_| factor != 1.0) {
                row[c] = decimals(if kind == ReportKind::Shares {
                    value * factor
                } else {
                    value / factor
                });
            }
        }
    }
    table
}

/// Whether a column of a report counts shares, or is an amount per share.
fn needs_adjusting(kind: ReportKind, column: &str) -> bool {
    match kind {
        ReportKind::Eps | ReportKind::Shares => !CONSTANT_FIELDS.contains(&column),
        ReportKind::Dividends => column == "amount",
        _ => false,
    }
}

/// Plain number text with at most four decimals.
pub fn decimals(value: f64) -> String {
    let text = format!("{value:.4}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A date from text such as "2024-06-15".
    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    /// Apple's last two splits, used in several tests.
    fn apple() -> Vec<Split> {
        vec![
            Split {
                date: d("2020-08-31"),
                factor: 4.0,
            },
            Split {
                date: d("2014-06-09"),
                factor: 7.0,
            },
        ]
    }

    /// Makes a table from plain text values.
    fn table(columns: &[&str], rows: &[&[&str]]) -> Table {
        let owned = |row: &[&str]| row.iter().map(|s| s.to_string()).collect();
        Table {
            columns: owned(columns),
            rows: rows.iter().map(|r| owned(r)).collect(),
        }
    }

    /// All values of one column, from top to bottom.
    fn column(table: &Table, c: usize) -> Vec<&str> {
        table.rows.iter().map(|row| row[c].as_str()).collect()
    }

    /// Old dividends are divided by every split after them, and only by those.
    #[test]
    fn dividends() {
        let raw = table(
            &["ex_dividend_date", "amount"],
            &[
                &["2020-11-06", "0.205"],
                &["2020-08-07", "0.82"],
                &["2014-08-07", "0.47"],
                &["2014-05-08", "3.29"],
            ],
        );
        let adjusted = adjust_table(ReportKind::Dividends, &raw, &apple());
        assert_eq!(column(&adjusted, 1), ["0.205", "0.205", "0.1175", "0.1175"]);
    }

    /// For figures from the SEC, the filing date counts, not the period's end.
    #[test]
    fn filed_figures_include_the_splits_up_to_their_filing() {
        // Apple's 2019 and 2020 figures, first as filed before the 2020 split,
        // then after it.
        let eps = table(
            &["fiscalDateEnding", "filed", "epsDiluted"],
            &[
                &["2020-06-27", "2021-07-28", "0.65"],
                &["2020-06-27", "2020-07-31", "2.58"],
                &["2019-09-28", "", "11.89"],
            ],
        );
        let adjusted = adjust_table(ReportKind::Eps, &eps, &apple());
        assert_eq!(column(&adjusted, 2), ["0.65", "0.645", "2.9725"]);
        let shares = table(
            &["fiscalDateEnding", "filed", "sharesDiluted"],
            &[
                &["2020-06-27", "2021-07-28", "17419154000"],
                &["2020-06-27", "2020-07-31", "4354788000"],
            ],
        );
        let adjusted = adjust_table(ReportKind::Shares, &shares, &apple());
        assert_eq!(column(&adjusted, 2), ["17419154000", "17419152000"]);
        assert_eq!(column(&adjusted, 1), ["2021-07-28", "2020-07-31"]);
    }

    /// A spin-off lowers the price, but nobody gets more shares.
    #[test]
    fn spin_offs_change_prices_but_not_shares() {
        let ibm = [Split {
            date: d("2021-11-04"),
            factor: 1.046,
        }];
        assert_eq!(share_factor(&ibm, d("2021-01-01")), 1.0);
        let days = [("2021-11-03", 127.13), ("2021-11-04", 120.85)];
        let points = days.map(|(date, value)| Point {
            date: d(date),
            value,
        });
        let adjusted = adjust_prices(&points, &ibm);
        let change = adjusted[1].value / adjusted[0].value - 1.0;
        assert!((change + 0.0057).abs() < 0.0001, "{change}"); // not -4.9%
    }

    /// Simple fractions are splits. Odd factors, such as 1.046, are spin-offs.
    #[test]
    fn telling_splits_from_spin_offs() {
        let real = |factor| {
            Split {
                date: d("2020-01-01"),
                factor,
            }
            .changes_share_count()
        };
        for factor in [
            2.0, 10.0, 1.5, 1.25, 1.1, 1.05, 0.1, 0.0667, 0.125, 1.3333, 0.02, 0.0333,
        ] {
            assert!(real(factor), "{factor}");
        }
        for factor in [1.046, 1.0238, 1.281] {
            assert!(!real(factor), "{factor}");
        }
    }
}
