//! Financial ratios worked out from a company's reports.
//!
//! Annual ratios use fiscal years. Quarterly ones use the trailing four
//! quarters for amounts earned over time, such as revenue, and the quarter's
//! end for balances. Percentages have names ending in `_pct`.

use chrono::NaiveDate;

use crate::{
    report::{Period, Report, ReportKind, Table, number},
    series::{Point, date_to_x, nearest},
    splits::{Split, adjust_table, decimals, share_factor},
};

pub struct Inputs<'a> {
    pub income: &'a Report,
    pub balance: &'a Report,
    pub cash_flow: &'a Report,
    /// Per-share figures and share counts as filed.
    pub eps: &'a Report,
    pub shares: &'a Report,
    /// Without these, everything per share is left out, as it could be wrong.
    pub splits: Option<Vec<Split>>,
    /// Unadjusted closing prices.
    pub prices: Option<&'a Report>,
}

const COLUMNS: [&str; 21] = [
    "fiscalDateEnding",
    "gross_margin_pct",
    "operating_margin_pct",
    "net_margin_pct",
    "free_cash_flow_margin_pct",
    "return_on_equity_pct",
    "return_on_assets_pct",
    "revenue_growth_pct",
    "eps_growth_pct",
    "current_ratio",
    "quick_ratio",
    "debt_to_equity",
    "interest_coverage",
    "eps",
    "dividends_per_share",
    "payout_ratio_pct",
    "dividend_yield_pct",
    "pe_ratio",
    "ps_ratio",
    "pb_ratio",
    "price_to_free_cash_flow",
];

pub fn compute(inputs: &Inputs) -> Report {
    let splits = inputs.splits.as_deref();
    let prices = inputs
        .prices
        .map(|r| r.table(Period::Annual).points(1))
        .unwrap_or_default();
    let tables = [Period::Annual, Period::Quarterly].map(|period| {
        let source = |table: Table| Source {
            table,
            trailing: period == Period::Quarterly,
        };
        let adjusted = |kind, report: &Report| {
            let adjust = |splits| adjust_table(kind, report.table(period), splits);
            source(splits.map(adjust).unwrap_or_default())
        };
        let company = Company {
            income: source(inputs.income.table(period).clone()),
            balance: source(inputs.balance.table(period).clone()),
            cash_flow: source(inputs.cash_flow.table(period).clone()),
            eps: adjusted(ReportKind::Eps, inputs.eps),
            shares: adjusted(ReportKind::Shares, inputs.shares),
        };
        let rows = company.income.table.rows.iter().map(|row| {
            let price = splits.and_then(|splits| price_at(&prices, splits, row[0].parse().ok()?));
            company.ratios(&row[0], price)
        });
        Table {
            columns: COLUMNS.map(String::from).to_vec(),
            rows: rows.collect(),
        }
    });
    Report {
        tables: tables.into(),
    }
}

struct Company {
    income: Source,
    balance: Source,
    cash_flow: Source,
    eps: Source,
    shares: Source,
}

impl Company {
    fn ratios(&self, date: &str, price: Option<f64>) -> Vec<String> {
        let Company {
            income,
            balance,
            cash_flow,
            eps: per_share,
            shares,
        } = self;
        let revenue = income.flow(date, "totalRevenue");
        let net_income = income.flow(date, "netIncome");
        let equity = balance.at(date, "totalShareholderEquity");
        let current_assets = balance.at(date, "totalCurrentAssets");
        let current_liabilities = balance.at(date, "totalCurrentLiabilities");
        // A company without inventory may not report any.
        let inventory = balance.at(date, "inventory").unwrap_or(0.0);
        let free_cash_flow = cash_flow
            .flow(date, "operatingCashflow")
            .zip(cash_flow.flow(date, "capitalExpenditures"))
            .map(|(operating, capital)| operating - capital.abs());
        let dividends = cash_flow.flow(date, "dividendPayout").map(f64::abs);
        let eps = per_share.flow(date, "epsDiluted");
        let shares = shares.at(date, "sharesDiluted");
        let market_value = price.zip(shares).map(|(price, shares)| price * shares);
        let percent = |a: Option<f64>, b: Option<f64>| ratio(a, b).map(|r| r * 100.0);

        let values = [
            percent(income.flow(date, "grossProfit"), revenue),
            percent(income.flow(date, "operatingIncome"), revenue),
            percent(net_income, revenue),
            percent(free_cash_flow, revenue),
            percent(net_income, equity),
            percent(net_income, balance.at(date, "totalAssets")),
            growth(revenue, income.flow_year_before(date, "totalRevenue")),
            growth(eps, per_share.flow_year_before(date, "epsDiluted")),
            ratio(current_assets, current_liabilities),
            ratio(
                current_assets.map(|assets| assets - inventory),
                current_liabilities,
            ),
            ratio(balance.at(date, "totalDebt"), equity),
            ratio(
                income.flow(date, "ebit"),
                income.flow(date, "interestExpense"),
            ),
            eps,
            ratio(dividends, shares),
            percent(dividends, net_income),
            percent(dividends, market_value),
            ratio(price, eps),
            ratio(market_value, revenue),
            ratio(market_value, equity),
            ratio(market_value, free_cash_flow),
        ];
        std::iter::once(date.to_string())
            .chain(values.map(|v| v.map(decimals).unwrap_or_default()))
            .collect()
    }
}

/// Ratios to nothing, or to a loss or negative equity, mean little.
fn ratio(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    Some(a? / b.filter(|b| *b > 0.0)?)
}

fn growth(now: Option<f64>, before: Option<f64>) -> Option<f64> {
    Some((ratio(now, before)? - 1.0) * 100.0)
}

/// The closing price at a period's end, in today's shares.
fn price_at(closes: &[Point], splits: &[Split], date: NaiveDate) -> Option<f64> {
    let close = nearest(closes, date_to_x(date))?;
    let distance = (close.date - date).num_days().abs();
    (distance <= 7).then(|| close.value / share_factor(splits, close.date))
}

struct Source {
    table: Table,
    /// Whether amounts over time cover the last four rows, not just one.
    trailing: bool,
}

impl Source {
    fn value(&self, row: usize, field: &str) -> Option<f64> {
        let column = self.table.columns.iter().position(|c| c == field)?;
        number(&self.table.rows.get(row)?[column])
    }

    fn row(&self, date: &str) -> Option<usize> {
        self.table.rows.iter().position(|row| row[0] == date)
    }

    /// A balance on a date.
    fn at(&self, date: &str, field: &str) -> Option<f64> {
        self.value(self.row(date)?, field)
    }

    /// An amount over the year that ends on a date.
    fn flow(&self, date: &str, field: &str) -> Option<f64> {
        self.flow_from(self.row(date)?, field)
    }

    fn flow_year_before(&self, date: &str, field: &str) -> Option<f64> {
        let row = self.row(date)?;
        let before = row + if self.trailing { 4 } else { 1 };
        // Guards against missing periods and changed fiscal years.
        let days = self.days_between(before, row)?;
        (330..=400)
            .contains(&days)
            .then(|| self.flow_from(before, field))?
    }

    fn flow_from(&self, row: usize, field: &str) -> Option<f64> {
        if !self.trailing {
            return self.value(row, field);
        }
        (self.days_between(row + 3, row)? <= 300).then_some(())?;
        (row..row + 4).map(|row| self.value(row, field)).sum()
    }

    fn days_between(&self, older: usize, newer: usize) -> Option<i64> {
        let date = |row: usize| self.table.rows.get(row)?[0].parse::<NaiveDate>().ok();
        Some((date(newer)? - date(older)?).num_days())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(columns: &str, rows: &[&str]) -> Table {
        let split = |line: &str| line.split(',').map(String::from).collect::<Vec<_>>();
        Table {
            columns: split(columns),
            rows: rows.iter().map(|r| split(r)).collect(),
        }
    }

    fn get(report: &Report, period: Period, row: usize, column: &str) -> String {
        let table = report.table(period);
        table.rows[row][table.columns.iter().position(|c| c == column).unwrap()].clone()
    }

    #[test]
    fn annual_and_trailing_ratios() {
        let quarters = [
            "2025-12-31",
            "2025-09-30",
            "2025-06-30",
            "2025-03-31",
            "2024-12-31",
        ];
        let lines = |values: &str| quarters.map(|q| format!("{q},{values}"));
        fn refs(lines: &[String]) -> Vec<&str> {
            lines.iter().map(String::as_str).collect()
        }

        let columns = "fiscalDateEnding,totalRevenue,grossProfit,operatingIncome,netIncome,ebit,interestExpense";
        let income = Report {
            tables: vec![
                table(
                    columns,
                    &[
                        "2025-12-31,1000,600,300,200,310,10",
                        "2024-12-31,800,400,200,100,210,",
                    ],
                ),
                table(columns, &refs(&lines("250,150,75,50,80,2"))),
            ],
        };
        let columns = "fiscalDateEnding,totalCurrentAssets,totalCurrentLiabilities,inventory,\
                       totalDebt,totalShareholderEquity,totalAssets";
        let balance = Report {
            tables: vec![
                table(
                    columns,
                    &[
                        "2025-12-31,400,200,100,250,500,2000",
                        "2024-12-31,1,1,,1,-5,1000",
                    ],
                ),
                table(columns, &refs(&lines("400,200,100,250,500,2000"))),
            ],
        };
        let columns = "fiscalDateEnding,operatingCashflow,capitalExpenditures,dividendPayout";
        let cash = Report {
            tables: vec![
                table(columns, &["2025-12-31,300,100,50"]),
                table(columns, &refs(&lines("75,25,12.5"))),
            ],
        };
        // As filed before a 2:1 split, except for the last quarter's EPS.
        let columns = "fiscalDateEnding,filed,epsDiluted";
        let mut quarters = lines("2026-01-30,1");
        quarters[0] = "2025-12-31,2026-03-01,0.5".into();
        let eps = Report {
            tables: vec![
                table(
                    columns,
                    &["2025-12-31,2026-01-30,4", "2024-12-31,2025-01-30,2"],
                ),
                table(columns, &refs(&quarters)),
            ],
        };
        let columns = "fiscalDateEnding,filed,sharesDiluted";
        let shares = Report {
            tables: vec![
                table(columns, &["2025-12-31,2026-01-30,50"]),
                table(columns, &refs(&lines("2026-01-30,50"))),
            ],
        };
        // 80 before the split is 40 in today's shares.
        let prices = Report {
            tables: vec![table("date,close", &["2026-02-27,41", "2025-12-31,80"])],
        };
        let splits = Some(vec![Split {
            date: "2026-02-10".parse().unwrap(),
            factor: 2.0,
        }]);
        let mut inputs = Inputs {
            income: &income,
            balance: &balance,
            cash_flow: &cash,
            eps: &eps,
            shares: &shares,
            splits,
            prices: Some(&prices),
        };
        let report = compute(&inputs);
        // A year made of four equal quarters gives the same ratios both ways.
        for period in [Period::Annual, Period::Quarterly] {
            for (column, expected) in [
                ("gross_margin_pct", "60"),
                ("operating_margin_pct", "30"),
                ("net_margin_pct", "20"),
                ("free_cash_flow_margin_pct", "20"),
                ("return_on_equity_pct", "40"),
                ("return_on_assets_pct", "10"),
                ("current_ratio", "2"),
                ("quick_ratio", "1.5"),
                ("debt_to_equity", "0.5"),
                ("eps", "2"),
                ("dividends_per_share", "0.5"),
                ("payout_ratio_pct", "25"),
                ("dividend_yield_pct", "1.25"),
                ("pe_ratio", "20"),
                ("ps_ratio", "4"),
                ("pb_ratio", "8"),
                ("price_to_free_cash_flow", "20"),
            ] {
                assert_eq!(
                    get(&report, period, 0, column),
                    expected,
                    "{period:?} {column}"
                );
            }
        }
        assert_eq!(get(&report, Period::Annual, 0, "interest_coverage"), "31");
        assert_eq!(get(&report, Period::Annual, 0, "revenue_growth_pct"), "25");
        assert_eq!(get(&report, Period::Annual, 0, "eps_growth_pct"), "100");
        // Negative equity, missing interest, no year before, too few quarters.
        assert_eq!(get(&report, Period::Annual, 1, "return_on_equity_pct"), "");
        assert_eq!(get(&report, Period::Annual, 1, "interest_coverage"), "");
        assert_eq!(get(&report, Period::Annual, 1, "revenue_growth_pct"), "");
        assert_eq!(get(&report, Period::Annual, 1, "pe_ratio"), ""); // no price that year
        assert_eq!(get(&report, Period::Quarterly, 2, "net_margin_pct"), "");

        // Without knowing the splits, valuations would be wrong, so leave them out.
        inputs.splits = None;
        let report = compute(&inputs);
        assert_eq!(get(&report, Period::Annual, 0, "pe_ratio"), "");
        assert_eq!(get(&report, Period::Annual, 0, "net_margin_pct"), "20");
    }
}
