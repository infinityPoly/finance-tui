//! Fundamental reports: which kinds exist, and their tables.

use chrono::NaiveDate;

use crate::series::Point;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReportKind {
    IncomeStatement,
    BalanceSheet,
    CashFlow,
    Earnings,
    EarningsEstimates,
    SharesOutstanding,
    Dividends,
    Splits,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    Annual,
    Quarterly,
}

impl ReportKind {
    pub const ALL: [ReportKind; 8] = [
        ReportKind::IncomeStatement,
        ReportKind::BalanceSheet,
        ReportKind::CashFlow,
        ReportKind::Earnings,
        ReportKind::EarningsEstimates,
        ReportKind::SharesOutstanding,
        ReportKind::Dividends,
        ReportKind::Splits,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ReportKind::IncomeStatement => "Income statement",
            ReportKind::BalanceSheet => "Balance sheet",
            ReportKind::CashFlow => "Cash flow",
            ReportKind::Earnings => "Earnings",
            ReportKind::EarningsEstimates => "Earnings estimates",
            ReportKind::SharesOutstanding => "Shares outstanding",
            ReportKind::Dividends => "Dividends",
            ReportKind::Splits => "Splits",
        }
    }

    /// Alpha Vantage's name for the endpoint.
    pub fn function(self) -> &'static str {
        match self {
            ReportKind::IncomeStatement => "INCOME_STATEMENT",
            ReportKind::BalanceSheet => "BALANCE_SHEET",
            ReportKind::CashFlow => "CASH_FLOW",
            ReportKind::Earnings => "EARNINGS",
            ReportKind::EarningsEstimates => "EARNINGS_ESTIMATES",
            ReportKind::SharesOutstanding => "SHARES_OUTSTANDING",
            ReportKind::Dividends => "DIVIDENDS",
            ReportKind::Splits => "SPLITS",
        }
    }

    /// CSV file names, in the same order as `Report::tables`: one, or annual
    /// then quarterly.
    pub fn files(self) -> &'static [&'static str] {
        match self {
            ReportKind::IncomeStatement => &[
                "income_statement_annual.csv",
                "income_statement_quarterly.csv",
            ],
            ReportKind::BalanceSheet => {
                &["balance_sheet_annual.csv", "balance_sheet_quarterly.csv"]
            }
            ReportKind::CashFlow => &["cash_flow_annual.csv", "cash_flow_quarterly.csv"],
            ReportKind::Earnings => &["earnings_annual.csv", "earnings_quarterly.csv"],
            ReportKind::EarningsEstimates => &[
                "earnings_estimates_annual.csv",
                "earnings_estimates_quarterly.csv",
            ],
            ReportKind::SharesOutstanding => &["shares_outstanding.csv"],
            ReportKind::Dividends => &["dividends.csv"],
            ReportKind::Splits => &["splits.csv"],
        }
    }

    pub fn has_quarterly(self) -> bool {
        self.files().len() > 1
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub tables: Vec<Table>,
}

impl Report {
    pub fn table(&self, period: Period) -> &Table {
        match period {
            Period::Quarterly if self.tables.len() > 1 => &self.tables[1],
            _ => &self.tables[0],
        }
    }
}

/// One row per period, newest first. Columns keep the API's field names and
/// the first one is the period's date. Missing values are empty strings.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// Fields that say the same thing for every period, so are not shown as rows.
const CONSTANT_FIELDS: [&str; 2] = ["reportedCurrency", "horizon"];

impl Table {
    /// Indexes of the columns worth showing: not the date, not constant, and
    /// not missing for every period.
    pub fn fields(&self) -> Vec<usize> {
        (1..self.columns.len())
            .filter(|&c| !CONSTANT_FIELDS.contains(&self.columns[c].as_str()))
            .filter(|&c| self.rows.iter().any(|row| !row[c].is_empty()))
            .collect()
    }

    pub fn currency(&self) -> Option<&str> {
        let column = self.columns.iter().position(|c| c == "reportedCurrency")?;
        self.rows
            .first()
            .map(|row| row[column].as_str())
            .filter(|s| !s.is_empty())
    }

    /// A field's numeric values, oldest first.
    pub fn points(&self, column: usize) -> Vec<Point> {
        let mut points: Vec<Point> = self
            .rows
            .iter()
            .filter_map(|row| {
                let date: NaiveDate = row[0].parse().ok()?;
                Some(Point {
                    date,
                    value: number(&row[column])?,
                })
            })
            .collect();
        points.sort_by_key(|p| p.date);
        points
    }
}

pub fn number(text: &str) -> Option<f64> {
    text.parse().ok().filter(|v: &f64| v.is_finite())
}
