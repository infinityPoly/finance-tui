//! Fundamental reports: which kinds exist, and their tables.

// chrono: dates. serde's `Deserialize` lets a `Table` be read from JSON.
use chrono::NaiveDate;
use serde::Deserialize;

use crate::{api::Source, series::Point};

/// The kinds of tables the app knows about a stock. `Eq` and `Hash` make it
/// usable as part of a key in a `HashMap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReportKind {
    IncomeStatement,
    BalanceSheet,
    CashFlow,
    Eps,
    Shares,
    Dividends,
    Splits,
    /// Worked out from other reports, not downloaded.
    Ratios,
    /// What a share may be worth, and what its price assumes. Worked out too.
    Dcf,
    /// Daily closing prices, shown in the Stocks tab.
    Prices,
    /// What a dollar costs in a currency, for the ratios of foreign companies.
    ExchangeRate,
    /// Single facts about a fund: fees, duration, and how it works. This and
    /// the kinds below have rows for things, not for periods.
    EtfFacts,
    /// How much of a fund is in each kind of asset, country and so on.
    EtfBreakdown,
    EtfHoldings,
    /// The totals of an investment firm's 13F report.
    FirmFacts,
    FirmHoldings,
}

/// Whether a table has a row for each year or for each quarter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    Annual,
    Quarterly,
}

/// Files that earlier versions of the app wrote, so that deleting still finds
/// them.
pub const OLD_FILES: [&str; 5] = [
    "earnings_annual.csv",
    "earnings_quarterly.csv",
    "earnings_estimates_annual.csv",
    "earnings_estimates_quarterly.csv",
    "shares_outstanding.csv",
];

impl ReportKind {
    /// The reports to list in the Fundamentals tab, in order.
    pub const LISTED: [ReportKind; 9] = [
        ReportKind::IncomeStatement,
        ReportKind::BalanceSheet,
        ReportKind::CashFlow,
        ReportKind::Eps,
        ReportKind::Shares,
        ReportKind::Dividends,
        ReportKind::Splits,
        ReportKind::Ratios,
        ReportKind::Dcf,
    ];

    /// Those that other tabs show, or that only serve to work out others.
    pub const OTHERS: [ReportKind; 7] = [
        ReportKind::Prices,
        ReportKind::ExchangeRate,
        ReportKind::EtfFacts,
        ReportKind::EtfBreakdown,
        ReportKind::EtfHoldings,
        ReportKind::FirmFacts,
        ReportKind::FirmHoldings,
    ];

    /// The name on the screen.
    pub fn label(self) -> &'static str {
        match self {
            ReportKind::IncomeStatement => "Income statement",
            ReportKind::BalanceSheet => "Balance sheet",
            ReportKind::CashFlow => "Cash flow",
            ReportKind::Eps => "Earnings per share",
            ReportKind::Shares => "Shares outstanding",
            ReportKind::Dividends => "Dividends",
            ReportKind::Splits => "Splits",
            ReportKind::Ratios => "Ratios",
            ReportKind::Dcf => "DCF valuation",
            ReportKind::Prices => "Closing prices",
            ReportKind::ExchangeRate => "Exchange rate",
            ReportKind::EtfFacts => "Fund facts",
            ReportKind::EtfBreakdown => "Fund breakdown",
            ReportKind::EtfHoldings => "Fund holdings",
            ReportKind::FirmFacts => "13F summary",
            ReportKind::FirmHoldings => "13F holdings",
        }
    }

    /// Where to download what this report needs, its own source first.
    pub fn sources(self) -> &'static [Source] {
        match self {
            ReportKind::IncomeStatement | ReportKind::BalanceSheet | ReportKind::CashFlow => {
                &[Source::Sec]
            }
            // Splits come with the prices. The ratios of foreign companies also
            // need an exchange rate: see `Reports::rate_for`.
            ReportKind::Eps | ReportKind::Shares | ReportKind::Ratios | ReportKind::Dcf => {
                &[Source::Sec, Source::Tiingo]
            }
            ReportKind::Dividends | ReportKind::Splits | ReportKind::Prices => &[Source::Tiingo],
            ReportKind::ExchangeRate => &[Source::Fred],
            // The yield is worked out from Tiingo's prices and dividends.
            ReportKind::EtfFacts => &[Source::SecEtf, Source::Tiingo],
            ReportKind::EtfBreakdown | ReportKind::EtfHoldings => &[Source::SecEtf],
            ReportKind::FirmFacts | ReportKind::FirmHoldings => &[Source::Sec13f],
        }
    }

    /// Whether the app works it out from other reports. Its figures can be
    /// compared as they are, and foreign companies need an exchange rate.
    pub fn is_calculated(self) -> bool {
        matches!(self, ReportKind::Ratios | ReportKind::Dcf)
    }

    /// Whether the source's figures ignore later splits.
    pub fn is_adjusted_here(self) -> bool {
        matches!(
            self,
            ReportKind::Eps | ReportKind::Shares | ReportKind::Dividends
        )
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
            ReportKind::Eps => &["eps_annual.csv", "eps_quarterly.csv"],
            ReportKind::Shares => &["shares_annual.csv", "shares_quarterly.csv"],
            ReportKind::Dividends => &["dividends.csv"],
            ReportKind::Splits => &["splits.csv"],
            ReportKind::Ratios => &["ratios_annual.csv", "ratios_quarterly.csv"],
            ReportKind::Dcf => &["dcf_annual.csv", "dcf_quarterly.csv"],
            ReportKind::Prices => &["prices.csv"],
            ReportKind::ExchangeRate => &["exchange_rate.csv"],
            ReportKind::EtfFacts => &["etf_facts.csv"],
            ReportKind::EtfBreakdown => &["etf_breakdown.csv"],
            ReportKind::EtfHoldings => &["etf_holdings.csv"],
            ReportKind::FirmFacts => &["13f_facts.csv"],
            ReportKind::FirmHoldings => &["13f_holdings.csv"],
        }
    }

    /// Whether there are two tables, so that `a` can switch between them.
    pub fn has_quarterly(self) -> bool {
        self.files().len() > 1
    }
}

/// A report's tables: one, or an annual and a quarterly one.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub tables: Vec<Table>,
}

impl Report {
    /// The table for a period. Reports with a single table always give that
    /// one.
    pub fn table(&self, period: Period) -> &Table {
        match period {
            Period::Quarterly if self.tables.len() > 1 => &self.tables[1],
            _ => &self.tables[0],
        }
    }
}

/// One row per period, newest first. Columns keep the API's field names and
/// the first one is the period's date. Missing values are empty strings.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// How many of the shares in a company's reports one share listed in the US
/// stands for. Empty if unknown.
pub const PER_LISTED_SHARE: &str = "ordinarySharesPerListedShare";

/// Fields about the figures, not shown as rows.
pub const CONSTANT_FIELDS: [&str; 3] = ["reportedCurrency", "filed", PER_LISTED_SHARE];

impl Table {
    /// Indexes of the columns worth showing: not the date, not constant, and
    /// not missing for every period.
    pub fn fields(&self) -> Vec<usize> {
        (1..self.columns.len())
            .filter(|&c| !CONSTANT_FIELDS.contains(&self.columns[c].as_str()))
            .filter(|&c| self.rows.iter().any(|row| !row[c].is_empty()))
            .collect()
    }

    /// The currency of the amounts, if the table says so.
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

/// Reads a number. `None` for empty text, for other text, and for infinity or
/// "not a number".
pub fn number(text: &str) -> Option<f64> {
    text.parse().ok().filter(|v: &f64| v.is_finite())
}
