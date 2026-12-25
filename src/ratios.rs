//! Financial ratios worked out from a company's reports.
//!
//! Annual ratios use fiscal years. Quarterly ones use the trailing four
//! quarters for amounts earned over time, such as revenue, and the quarter's
//! end for balances. Percentages have names ending in `_pct`.

// chrono: `NaiveDate` is a day. Subtracting two gives the time between them.
use chrono::NaiveDate;

use crate::{
    report::{PER_LISTED_SHARE, Period, Report, ReportKind, Table, number},
    series::{Point, date_to_x, nearest},
    splits::{Split, adjust_table, decimals, share_factor},
};

/// All that the ratios are worked out from. It borrows the reports (`'a` says
/// that they must outlive it), so nothing large is copied.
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
    /// What a dollar costs, for companies that report in another currency.
    pub rates: Option<&'a Report>,
}

impl Inputs<'_> {
    /// Whether nothing says what a foreign company's listed share stands for.
    pub fn lacks_listed_share(&self) -> bool {
        let domestic = self.is_in_dollars();
        let known = |table: &Table| {
            let mut rows = table.rows.iter();
            rows.any(|row| listed_share(table, row, domestic).is_some())
        };
        let tables = [self.eps, self.shares].map(|report| report.table(Period::Annual));
        let mut with_figures = tables.iter().filter(|t| !t.fields().is_empty()).peekable();
        with_figures.peek().is_some() && !with_figures.any(|table| known(table))
    }

    /// Whether the reports are in US dollars, as the prices are.
    fn is_in_dollars(&self) -> bool {
        let currency = self.income.table(Period::Annual).currency();
        currency.is_none_or(|currency| currency == "USD")
    }
}

/// How many of the shares in this row one listed share stands for. Files of
/// earlier versions of the app do not say.
fn listed_share(table: &Table, row: &[String], domestic: bool) -> Option<f64> {
    match table.columns.iter().position(|c| c == PER_LISTED_SHARE) {
        Some(column) => number(&row[column]).filter(|count| *count > 0.0),
        None => domestic.then_some(1.0),
    }
}

/// The columns of the ratios table, in the order in which `Company::ratios`
/// works them out.
pub const COLUMNS: [&str; 22] = [
    "fiscalDateEnding",
    "gross_margin_pct",
    "operating_margin_pct",
    "net_margin_pct",
    "free_cash_flow_margin_pct",
    "return_on_equity_pct",
    "return_on_assets_pct",
    "return_on_invested_capital_pct",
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

/// Works out the annual and the quarterly table of ratios, with a row for each
/// period of the income statement.
pub fn compute(inputs: &Inputs) -> Report {
    let market = Market::new(inputs);
    let tables = [Period::Annual, Period::Quarterly].map(|period| {
        let company = Company::new(inputs, period);
        let rows = company.income.table.rows.iter().map(|row| {
            let price = row[0].parse().ok().and_then(|date| market.price_on(date));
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

/// The prices of a company's shares, and what is needed to compare them with
/// its reports.
pub struct Market {
    /// Unadjusted closing prices in dollars.
    pub prices: Vec<Point>,
    rates: Vec<Point>,
    splits: Option<Vec<Split>>,
    domestic: bool,
}

impl Market {
    /// Reads the prices and exchange rates from their reports.
    pub fn new(inputs: &Inputs) -> Self {
        let points = |report: Option<&Report>| {
            report
                .map(|r| r.table(Period::Annual).points(1))
                .unwrap_or_default()
        };
        Self {
            prices: points(inputs.prices),
            rates: points(inputs.rates),
            splits: inputs.splits.clone(),
            domestic: inputs.is_in_dollars(),
        }
    }

    /// The price in dollars near a date, in today's shares.
    pub fn dollars_on(&self, date: NaiveDate) -> Option<f64> {
        price_at(&self.prices, self.splits.as_deref()?, date)
    }

    /// The same in the currency of the reports, to compare with the figures
    /// there.
    pub fn price_on(&self, date: NaiveDate) -> Option<f64> {
        let rate = if self.domestic {
            1.0
        } else {
            point_near(&self.rates, date, 10)?.value // published once a week
        };
        Some(self.dollars_on(date)? * rate)
    }
}

/// A company's reports for one kind of period, ready for looking up figures.
/// The DCF uses it too.
pub struct Company {
    pub income: Source,
    pub balance: Source,
    pub cash_flow: Source,
    eps: Source,
    shares: Source,
    /// Whether it reports in dollars.
    domestic: bool,
}

impl Company {
    /// Copies the tables, with everything per share in today's shares.
    pub fn new(inputs: &Inputs, period: Period) -> Self {
        let source = |table: Table| Source {
            table,
            trailing: period == Period::Quarterly,
        };
        let adjusted = |kind, report: &Report| {
            let adjust = |splits: &Vec<Split>| adjust_table(kind, report.table(period), splits);
            source(inputs.splits.as_ref().map(adjust).unwrap_or_default())
        };
        Self {
            income: source(inputs.income.table(period).clone()),
            balance: source(inputs.balance.table(period).clone()),
            cash_flow: source(inputs.cash_flow.table(period).clone()),
            eps: adjusted(ReportKind::Eps, inputs.eps),
            shares: adjusted(ReportKind::Shares, inputs.shares),
            domestic: inputs.is_in_dollars(),
        }
    }

    /// Cash from the business minus investments, over the year to a date.
    pub fn free_cash_flow(&self, date: &str) -> Option<f64> {
        let operating = self.cash_flow.flow(date, "operatingCashflow")?;
        let capital = self.cash_flow.flow(date, "capitalExpenditures")?;
        Some(operating - capital.abs())
    }

    /// The price of one of the shares that a table counts, from that of a
    /// listed one.
    fn share_price(&self, counted_in: &Source, date: &str, price: Option<f64>) -> Option<f64> {
        let row = &counted_in.table.rows[counted_in.row(date)?];
        Some(price? / listed_share(&counted_in.table, row, self.domestic)?)
    }

    /// What all shares counted on a date cost together, at this price.
    pub fn market_value(&self, date: &str, price: Option<f64>) -> Option<f64> {
        let shares = self.shares.at(date, "sharesDiluted")?;
        Some(self.share_price(&self.shares, date, price)? * shares)
    }

    /// One row of the table: the date, then each ratio as text. Text is empty
    /// where a figure is missing. `price` is in the currency of the reports.
    fn ratios(&self, date: &str, price: Option<f64>) -> Vec<String> {
        let Company {
            income,
            balance,
            cash_flow,
            eps: per_share,
            shares: share_counts,
            ..
        } = self;
        let revenue = income.flow(date, "totalRevenue");
        let net_income = income.flow(date, "netIncome");
        let equity = balance.at(date, "totalShareholderEquity");
        let current_assets = balance.at(date, "totalCurrentAssets");
        let current_liabilities = balance.at(date, "totalCurrentLiabilities");
        // A company without inventory may not report any.
        let inventory = balance.at(date, "inventory").unwrap_or(0.0);
        let free_cash_flow = self.free_cash_flow(date);
        let dividends = cash_flow.flow(date, "dividendPayout").map(f64::abs);
        let eps = per_share.flow(date, "epsDiluted");
        let shares = share_counts.at(date, "sharesDiluted");
        let market_value = self.market_value(date, price);
        let percent = |a: Option<f64>, b: Option<f64>| ratio(a, b).map(|r| r * 100.0);

        let values = [
            percent(income.flow(date, "grossProfit"), revenue),
            percent(income.flow(date, "operatingIncome"), revenue),
            percent(net_income, revenue),
            percent(free_cash_flow, revenue),
            percent(net_income, equity),
            percent(net_income, balance.at(date, "totalAssets")),
            percent(self.profit_after_tax(date), self.invested_capital(date)),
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
            ratio(self.share_price(per_share, date, price), eps),
            ratio(market_value, revenue),
            ratio(market_value, equity),
            ratio(market_value, free_cash_flow),
        ];
        std::iter::once(date.to_string())
            .chain(values.map(|v| v.map(decimals).unwrap_or_default()))
            .collect()
    }
}

/// The two parts of the return on invested capital (ROIC). Sources define it
/// in different ways; this is a common one that uses few figures.
impl Company {
    /// Profit from the business, after tax but before paying lenders.
    fn profit_after_tax(&self, date: &str) -> Option<f64> {
        let flow = |field| self.income.flow(date, field);
        let profit = flow("operatingIncome").or_else(|| flow("ebit"))?;
        let tax = flow("incomeTaxExpense")?;
        let before_tax = flow("incomeBeforeTax").or_else(|| Some(flow("netIncome")? + tax))?;
        // One-off effects can take the rate out of bounds, and losses have none.
        let rate = ratio(Some(tax), Some(before_tax)).map_or(0.0, |rate| rate.clamp(0.0, 1.0));
        Some(profit * (1.0 - rate))
    }

    /// The money from owners and lenders that is at work in the business.
    fn invested_capital(&self, date: &str) -> Option<f64> {
        let at = |field| self.balance.at(date, field);
        let debt = at("totalDebt").or_else(|| {
            // Companies without debt may not report any, but some that do
            // have it may not say how much.
            let signs = [
                at("shortTermDebt"),
                at("longTermDebt"),
                self.income.flow(date, "interestExpense"),
            ];
            let has_debt = signs.into_iter().flatten().any(|value| value != 0.0);
            (!has_debt).then_some(0.0)
        })?;
        Some(at("totalShareholderEquity")? + debt - at("cashAndCashEquivalents")?)
    }
}

/// Ratios to nothing, or to a loss or negative equity, mean little.
fn ratio(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    Some(a? / b.filter(|b| *b > 0.0)?)
}

/// The change from `before` to `now` in percent.
fn growth(now: Option<f64>, before: Option<f64>) -> Option<f64> {
    Some((ratio(now, before)? - 1.0) * 100.0)
}

/// The value closest to a date, if at most so many days away.
fn point_near(points: &[Point], date: NaiveDate, days: i64) -> Option<Point> {
    let point = nearest(points, date_to_x(date))?;
    ((point.date - date).num_days().abs() <= days).then_some(point)
}

/// The closing price at a period's end, in today's shares.
fn price_at(closes: &[Point], splits: &[Split], date: NaiveDate) -> Option<f64> {
    let close = point_near(closes, date, 7)?;
    Some(close.value / share_factor(splits, close.date))
}

/// One report's table, with functions to look up its figures by date and field.
pub struct Source {
    pub table: Table,
    /// Whether amounts over time cover the last four rows, not just one.
    pub trailing: bool,
}

impl Source {
    /// The figure in a row, or `None` if the field or the figure is missing.
    /// Each `?` leaves the function early with `None`.
    fn value(&self, row: usize, field: &str) -> Option<f64> {
        let column = self.table.columns.iter().position(|c| c == field)?;
        number(&self.table.rows.get(row)?[column])
    }

    /// The index of the row for a date.
    fn row(&self, date: &str) -> Option<usize> {
        self.table.rows.iter().position(|row| row[0] == date)
    }

    /// A balance on a date.
    pub fn at(&self, date: &str, field: &str) -> Option<f64> {
        self.value(self.row(date)?, field)
    }

    /// An amount over the year that ends on a date.
    pub fn flow(&self, date: &str, field: &str) -> Option<f64> {
        self.flow_from(self.row(date)?, field)
    }

    /// The same amount a year earlier, for growth.
    fn flow_year_before(&self, date: &str, field: &str) -> Option<f64> {
        let row = self.row(date)?;
        let before = row + if self.trailing { 4 } else { 1 };
        // Guards against missing periods and changed fiscal years.
        let days = self.days_between(before, row)?;
        (330..=400)
            .contains(&days)
            .then(|| self.flow_from(before, field))?
    }

    /// The amount in a row, or for quarters the sum of four rows. `None` if one
    /// of the four is missing, or listed twice with dates a day apart.
    fn flow_from(&self, row: usize, field: &str) -> Option<f64> {
        if !self.trailing {
            return self.value(row, field);
        }
        let days = self.days_between(row + 3, row)?;
        (240..=300).contains(&days).then_some(())?;
        (row..row + 4).map(|row| self.value(row, field)).sum()
    }

    /// The days between the dates of two rows, which shows whether periods are
    /// missing.
    fn days_between(&self, older: usize, newer: usize) -> Option<i64> {
        let date = |row: usize| self.table.rows.get(row)?[0].parse::<NaiveDate>().ok();
        Some((date(newer)? - date(older)?).num_days())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Makes a table from lines of values with commas between them.
    fn table(columns: &str, rows: &[&str]) -> Table {
        let split = |line: &str| line.split(',').map(String::from).collect::<Vec<_>>();
        Table {
            columns: split(columns),
            rows: rows.iter().map(|r| split(r)).collect(),
        }
    }

    /// One ratio as text, by its row and column name.
    fn get(report: &Report, period: Period, row: usize, column: &str) -> String {
        let table = report.table(period);
        table.rows[row][table.columns.iter().position(|c| c == column).unwrap()].clone()
    }

    /// Checks each ratio against numbers worked out by hand, for a year and for
    /// the four quarters that make up the same year.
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
        /// Borrows each line as `&str`, which is what `table` takes.
        fn refs(lines: &[String]) -> Vec<&str> {
            lines.iter().map(String::as_str).collect()
        }

        let columns = "fiscalDateEnding,totalRevenue,grossProfit,operatingIncome,netIncome,ebit,interestExpense,\
                       incomeBeforeTax,incomeTaxExpense";
        let income = Report {
            tables: vec![
                table(
                    columns,
                    &[
                        "2025-12-31,1000,600,300,200,310,10,250,50",
                        "2024-12-31,800,400,200,100,210,,,",
                    ],
                ),
                table(columns, &refs(&lines("250,150,75,50,80,2,62.5,12.5"))),
            ],
        };
        let columns = "fiscalDateEnding,totalCurrentAssets,totalCurrentLiabilities,inventory,\
                       totalDebt,totalShareholderEquity,totalAssets,cashAndCashEquivalents";
        let balance = Report {
            tables: vec![
                table(
                    columns,
                    &[
                        "2025-12-31,400,200,100,250,500,2000,83.3333333333",
                        "2024-12-31,1,1,,1,-5,1000,",
                    ],
                ),
                table(
                    columns,
                    &refs(&lines("400,200,100,250,500,2000,83.3333333333")),
                ),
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
            rates: None,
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
                ("return_on_invested_capital_pct", "36"),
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

    /// Dollar prices must be converted, and divided by the number of shares
    /// that one US-listed share stands for.
    #[test]
    fn foreign_companies_are_valued_in_their_own_currency() {
        // A listed share stands for three ordinary ones, and a dollar costs 80.
        let report = |columns: &str, rows: &[&str]| Report {
            tables: vec![table(columns, rows), Table::default()],
        };
        let income = report(
            "fiscalDateEnding,reportedCurrency,totalRevenue",
            &["2025-12-31,INR,8000", "2024-12-31,INR,8000"],
        );
        let nothing = report("fiscalDateEnding,reportedCurrency", &[]);
        let columns = |field| format!("fiscalDateEnding,filed,{PER_LISTED_SHARE},{field}");
        let rows = ["2025-12-31,2026-02-01,3,100", "2024-12-31,2025-02-01,,100"];
        let eps = report(&columns("epsDiluted"), &rows);
        let shares = report(&columns("sharesDiluted"), &rows);
        let prices = report("date,close", &["2025-12-31,60", "2024-12-31,60"]);
        let rates = report("date,perDollar", &["2025-12-24,80", "2024-12-31,80"]);
        let mut inputs = Inputs {
            income: &income,
            balance: &nothing,
            cash_flow: &nothing,
            eps: &eps,
            shares: &shares,
            splits: Some(Vec::new()),
            prices: Some(&prices),
            rates: Some(&rates),
        };
        // 60 dollars are 4800 rupees for three shares, so 1600 for one.
        let result = compute(&inputs);
        assert_eq!(get(&result, Period::Annual, 0, "pe_ratio"), "16");
        assert_eq!(get(&result, Period::Annual, 0, "ps_ratio"), "20");
        assert_eq!(get(&result, Period::Annual, 0, "eps"), "100");
        // Filed when a listed share stood for an unknown number.
        assert_eq!(get(&result, Period::Annual, 1, "pe_ratio"), "");
        assert!(!inputs.lacks_listed_share());

        inputs.rates = None;
        let result = compute(&inputs);
        assert_eq!(get(&result, Period::Annual, 0, "pe_ratio"), "");
        assert_eq!(get(&result, Period::Annual, 0, "eps"), "100");

        // Files of earlier versions do not say how many shares it is.
        let old = report("fiscalDateEnding,filed,epsDiluted", &["2025-12-31,,100"]);
        (inputs.eps, inputs.shares, inputs.rates) = (&old, &nothing, Some(&rates));
        assert_eq!(get(&compute(&inputs), Period::Annual, 0, "pe_ratio"), "");
        assert!(inputs.lacks_listed_share());
        // That only matters where there is something to divide by.
        inputs.eps = &nothing;
        assert!(!inputs.lacks_listed_share());
    }

    /// Some files, such as Deere's, have a quarter twice. It must not count
    /// twice.
    #[test]
    fn a_repeated_quarter_gives_no_yearly_sum() {
        let source = |dates: [&str; 4]| Source {
            table: table(
                "date,cash",
                &dates
                    .map(|date| format!("{date},1"))
                    .each_ref()
                    .map(|s| s.as_str()),
            ),
            trailing: true,
        };
        let good = source(["2017-01-29", "2016-10-30", "2016-07-31", "2016-04-30"]);
        assert_eq!(good.flow("2017-01-29", "cash"), Some(4.0));
        let twice = source(["2017-01-29", "2016-10-31", "2016-10-30", "2016-07-31"]);
        assert_eq!(twice.flow("2017-01-29", "cash"), None);
    }

    /// ROIC uses the next best figure if one is missing, but never guesses a
    /// debt.
    #[test]
    fn return_on_invested_capital_copes_with_missing_figures() {
        let company = |income: &str, balance: &str| {
            let source = |columns: &str, row: &str| Source {
                table: table(columns, &[&format!("2025-12-31,{row}")]),
                trailing: false,
            };
            let columns = "date,operatingIncome,ebit,incomeBeforeTax,incomeTaxExpense,netIncome,interestExpense";
            let income = source(columns, income);
            let columns =
                "date,totalShareholderEquity,totalDebt,shortTermDebt,cashAndCashEquivalents";
            Company {
                income,
                balance: source(columns, balance),
                cash_flow: source("date", ""),
                eps: source("date", ""),
                shares: source("date", ""),
                domestic: true,
            }
        };
        let profit = |income: &str| company(income, ",,,").profit_after_tax("2025-12-31");
        assert_eq!(profit("100,120,80,20,60,"), Some(75.0));
        assert_eq!(profit(",120,80,20,60,"), Some(90.0)); // EBIT instead
        assert_eq!(profit("100,,,20,60,"), Some(75.0)); // 80 before tax
        assert_eq!(profit("-50,,-60,-5,-55,"), Some(-50.0)); // no tax on a loss
        assert_eq!(profit("100,,80,-20,100,"), Some(100.0)); // a tax refund
        assert_eq!(profit(",,80,20,60,"), None);

        let capital = |interest: &str, balance: &str| {
            company(&format!(",,,,,{interest}"), balance).invested_capital("2025-12-31")
        };
        assert_eq!(capital("5", "300,200,50,100"), Some(400.0));
        assert_eq!(capital("", "300,,,100"), Some(200.0)); // no sign of debt
        assert_eq!(capital("5", "300,,,100"), None); // debt of unknown size
        assert_eq!(capital("", "300,,50,100"), None);
        assert_eq!(capital("", "300,200,50,"), None);
    }
}
