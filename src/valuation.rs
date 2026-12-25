//! What a company may be worth: a discounted cash flow (DCF), and the same
//! turned around.
//!
//! A DCF adds up the cash that a company may bring its owners in the future.
//! Cash that comes later counts less, as money could earn a return meanwhile.
//! Here the cash grows at one rate for five years. In the next five, that rate
//! moves to a low one, which then stays forever.
//!
//! The inverse DCF starts from the price instead, and finds the growth that
//! would justify it.
//!
//! The cash flow is after interest, so it belongs to the shareholders. Debt is
//! therefore not subtracted from the result, and cash not added.

// chrono: `NaiveDate` is a day.
use chrono::{Days, NaiveDate};

use crate::{
    assumptions::{Assumptions, LEAST_GAP},
    ratios::{Company, Inputs, Market},
    report::{Period, Report, Table},
    splits::decimals,
};

/// Growth in percent if a company's past does not tell.
const UNKNOWN_GROWTH: f64 = 5.0;
/// The most growth in percent to expect from the past. Few companies keep up
/// more than this for years.
const MOST_GROWTH: f64 = 15.0;
/// The years in which growth stays the same.
const STEADY_YEARS: i32 = 5;
/// The years after them, in which it moves to the final one.
const FADING_YEARS: i32 = 5;
/// The columns of the report, in the order in which `Valued::row` gives them.
pub const COLUMNS: [&str; 12] = [
    "fiscalDateEnding",
    "fair_value_per_share",
    "share_price",
    "price_to_fair_value_pct",
    "implied_growth_pct",
    "assumed_growth_pct",
    "revenue_growth_3_years_pct",
    "revenue_growth_5_years_pct",
    "implied_return_pct",
    "required_return_pct",
    "starting_cash_flow",
    "value_after_year_10_pct",
];

/// The value of all future cash, in total and of the part after year ten.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Value {
    pub total: f64,
    pub later: f64,
}

/// The rates of a forecast, in percent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rates {
    pub growth: f64,
    pub long_growth: f64,
    pub required_return: f64,
}

/// What a yearly cash flow is worth if it grows at these rates. `None` without
/// any cash to start from, or if the return is too close to the final growth.
pub fn fair_value(cash: f64, rates: Rates) -> Option<Value> {
    let Rates {
        growth,
        long_growth,
        required_return,
    } = rates;
    // The small number makes up for rounding, as 3.5 - 2.5 may be 0.9999999.
    if cash <= 0.0 || required_return - long_growth < LEAST_GAP - 1e-9 {
        return None;
    }
    let (mut cash, mut discount, mut sum) = (cash, 1.0, 0.0);
    for year in 1..=STEADY_YEARS + FADING_YEARS {
        let faded = f64::from((year - STEADY_YEARS).max(0)) / f64::from(FADING_YEARS);
        cash *= 1.0 + (growth + (long_growth - growth) * faded) / 100.0;
        discount *= 1.0 + required_return / 100.0;
        sum += cash / discount;
    }
    // The sum of all later years, which has a simple formula.
    let next = cash * (1.0 + long_growth / 100.0);
    let later = next / ((required_return - long_growth) / 100.0) / discount;
    Some(Value {
        total: sum + later,
        later,
    })
}

/// Finds where a function that only rises or only falls reaches a target, by
/// halving the range again and again. `None` if it does not in this range.
fn find(target: f64, [mut low, mut high]: [f64; 2], f: impl Fn(f64) -> Option<f64>) -> Option<f64> {
    let is_above = |x| Some(f(x)? > target);
    let low_is_above = is_above(low)?;
    if low_is_above == is_above(high)? {
        return None;
    }
    for _ in 0..60 {
        let middle = (low + high) / 2.0;
        if is_above(middle)? == low_is_above {
            low = middle;
        } else {
            high = middle;
        }
    }
    Some(low)
}

/// The growth in the first five years, in percent, that makes a company worth
/// its price.
pub fn implied_growth(cash: f64, rates: Rates, market_value: f64) -> Option<f64> {
    find(market_value, [-50.0, 100.0], |growth| {
        Some(fair_value(cash, Rates { growth, ..rates })?.total)
    })
}

/// The yearly return in percent for who buys at this price, if the cash grows
/// as assumed.
pub fn implied_return(cash: f64, rates: Rates, market_value: f64) -> Option<f64> {
    let lowest = rates.long_growth + LEAST_GAP;
    find(market_value, [lowest, 100.0], |required_return| {
        let rates = Rates {
            required_return,
            ..rates
        };
        Some(fair_value(cash, rates)?.total)
    })
}

/// Where the starting cash flow is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CashFrom {
    /// The last four quarters.
    Quarters,
    /// The last fiscal year, as there are no quarters to add up.
    Year,
    /// The average margin of the last five years.
    Average,
    /// The average, as the last twelve months brought no cash.
    AverageInstead,
    Typed,
    /// The reports lack a figure for it.
    Nowhere,
}

/// A company valued at one point in time, with what went into it.
#[derive(Debug, Clone, PartialEq)]
pub struct Valued {
    date: String,
    pub cash: Option<f64>,
    pub cash_from: CashFrom,
    pub rates: Rates,
    /// Whether pay in shares was counted as a cost.
    pub counts_share_pay: bool,
    /// Yearly growth of revenue over three and over five years, in percent.
    past_growth: [Option<f64>; 2],
    /// The price in dollars of one share listed in the US.
    pub price: Option<f64>,
    /// What all shares cost, in the currency of the reports.
    market_value: Option<f64>,
    /// Whether it looks like a bank or insurer. Lending is their business, so
    /// their cash flows say little.
    pub is_lender: bool,
}

impl Valued {
    /// The value of all future cash, in the currency of the reports.
    fn value(&self) -> Option<Value> {
        fair_value(self.cash?, self.rates)
    }

    /// What to know before trusting the result, if there is anything.
    pub fn warning(&self) -> Option<&'static str> {
        Some(match (self.cash, self.cash_from) {
            (None, _) => "The SEC data lacks a cash flow figure: type an amount with i",
            (Some(cash), _) if cash <= 0.0 => {
                "It spent more cash than came in, on average too: type an amount with i"
            }
            _ if self.is_lender => {
                "No current assets reported, as banks do: cash flow may say little here"
            }
            (_, CashFrom::AverageInstead) => {
                "The last year brought no cash, so this uses the 5-year average"
            }
            _ => return None,
        })
    }

    /// The fair value of a share in dollars at other rates.
    pub fn at(&self, rates: Rates) -> Option<f64> {
        self.per_share(fair_value(self.cash?, rates)?.total)
    }

    /// A share's part of an amount, in dollars. The market value has the same
    /// currency and shares as the amount, so nothing else needs converting.
    fn per_share(&self, amount: f64) -> Option<f64> {
        Some(amount / self.market_value.filter(|v| *v > 0.0)? * self.price?)
    }

    /// The figures as a row of the report, as text. Empty where one is missing.
    fn row(&self) -> Vec<String> {
        let value = self.value();
        let fair = value.and_then(|value| self.per_share(value.total));
        let known = self.cash.zip(self.market_value);
        let one_decimal = |v: Option<f64>| v.map(|v| (v * 10.0).round() / 10.0);
        let two_decimals = |v: Option<f64>| v.map(|v| (v * 100.0).round() / 100.0);
        let values = [
            two_decimals(fair),
            two_decimals(self.price),
            one_decimal(
                self.price
                    .zip(fair)
                    .map(|(price, fair)| price / fair * 100.0),
            ),
            one_decimal(known.and_then(|(cash, market)| implied_growth(cash, self.rates, market))),
            two_decimals(Some(self.rates.growth)),
            one_decimal(self.past_growth[0]),
            one_decimal(self.past_growth[1]),
            one_decimal(known.and_then(|(cash, market)| implied_return(cash, self.rates, market))),
            two_decimals(Some(self.rates.required_return)),
            self.cash,
            one_decimal(value.map(|value| value.later / value.total * 100.0)),
        ];
        std::iter::once(self.date.clone())
            .chain(values.map(|v| v.map(decimals).unwrap_or_default()))
            .collect()
    }
}

/// All that a valuation reads from.
struct Figures {
    annual: Company,
    quarterly: Company,
    market: Market,
}

impl Figures {
    /// The dates of the fiscal years that had ended by a date, newest first.
    fn years(&self, until: &str) -> impl Iterator<Item = &str> {
        let rows = self.annual.income.table.rows.iter();
        // Dates like 2026-12-31 sort the same as text.
        rows.map(|row| row[0].as_str()).filter(move |d| *d <= until)
    }

    /// Yearly growth of revenue in percent, over so many years up to a date.
    fn past_growth(&self, until: &str, years: i32) -> Option<f64> {
        let revenue = |date: &str| self.annual.income.flow(date, "totalRevenue");
        let last = self.years(until).next()?;
        let day: NaiveDate = last.parse().ok()?;
        let start = day.checked_sub_days(Days::new(years as u64 * 365))?;
        // Fiscal years may end on another day each time, such as a Saturday.
        let first = self.years(until).find(|date| {
            let date = date.parse::<NaiveDate>();
            date.is_ok_and(|date| (date - start).num_days().abs() <= 30)
        })?;
        let (now, before) = (revenue(last)?, revenue(first)?);
        let grew = now > 0.0 && before > 0.0;
        grew.then(|| ((now / before).powf(1.0 / f64::from(years)) - 1.0) * 100.0)
    }

    /// Pay in shares over the year to a date. If the quarters lack it, that of
    /// the last fiscal year. Zero if there is none.
    fn share_pay(&self, company: &Company, date: &str) -> f64 {
        let field = "stockBasedCompensation";
        let of_year = || self.annual.cash_flow.flow(self.years(date).next()?, field);
        let found = company.cash_flow.flow(date, field).or_else(of_year);
        found.unwrap_or(0.0)
    }

    /// What the average margin of up to five years gives with the sales of the
    /// year to a date.
    fn average_cash(&self, company: &Company, date: &str, counts_share_pay: bool) -> Option<f64> {
        let margins: Vec<f64> = self
            .years(date)
            .take(5)
            .filter_map(|year| {
                let revenue = self.annual.income.flow(year, "totalRevenue")?;
                let mut cash = self.annual.free_cash_flow(year)?;
                if counts_share_pay {
                    cash -= self.share_pay(&self.annual, year);
                }
                (revenue > 0.0).then_some(cash / revenue)
            })
            .collect();
        if margins.is_empty() {
            return None;
        }
        let revenue = company.income.flow(date, "totalRevenue");
        let revenue = revenue.or_else(|| {
            let year = self.years(date).next()?;
            self.annual.income.flow(year, "totalRevenue")
        })?;
        Some(margins.iter().sum::<f64>() / margins.len() as f64 * revenue)
    }

    /// Values the company with the reports up to `date`, at the price of
    /// `price_date`.
    fn value(
        &self,
        company: &Company,
        date: &str,
        price_date: NaiveDate,
        assumptions: &Assumptions,
    ) -> Valued {
        let counts_share_pay = !assumptions.ignore_share_pay;
        let latest = company.free_cash_flow(date).map(|cash| {
            if counts_share_pay {
                cash - self.share_pay(company, date)
            } else {
                cash
            }
        });
        let average = || self.average_cash(company, date, counts_share_pay);
        let newest = if company.cash_flow.trailing {
            CashFrom::Quarters
        } else {
            CashFrom::Year
        };
        let (cash, cash_from) = match latest {
            _ if assumptions.amount.is_some() => (assumptions.amount, CashFrom::Typed),
            _ if assumptions.use_average => (average(), CashFrom::Average),
            Some(cash) if cash > 0.0 => (Some(cash), newest),
            Some(_) => (average(), CashFrom::AverageInstead),
            None => (None, CashFrom::Nowhere),
        };
        let cash_from = if cash.is_some() {
            cash_from
        } else {
            CashFrom::Nowhere
        };

        let past_growth = [3, 5].map(|years| self.past_growth(date, years));
        // The lower one, as growth that slows down is common.
        let lower = past_growth.into_iter().flatten().reduce(f64::min);
        let expected = lower.map_or(UNKNOWN_GROWTH, |growth| growth.clamp(0.0, MOST_GROWTH));
        let expected = (expected * 10.0).round() / 10.0; // use what is shown
        let price = self.market.price_on(price_date);
        // A last quarter may come without a number of shares.
        let of_year = || self.annual.market_value(self.years(date).next()?, price);
        Valued {
            date: date.into(),
            cash,
            cash_from,
            rates: Rates {
                growth: assumptions.growth.unwrap_or(expected),
                long_growth: assumptions.long_growth(),
                required_return: assumptions.required_return(),
            },
            counts_share_pay,
            past_growth,
            price: self.market.dollars_on(price_date),
            market_value: company.market_value(date, price).or_else(of_year),
            is_lender: self.is_lender(date),
        }
    }

    /// Whether the last yearly balance sheet has assets but none that are
    /// "current", which is how banks and insurers report.
    fn is_lender(&self, date: &str) -> bool {
        let balance = &self.annual.balance;
        self.years(date).next().is_some_and(|year| {
            balance.at(year, "totalAssets").is_some()
                && balance.at(year, "totalCurrentAssets").is_none()
        })
    }

    /// Values the company at the last price, with its newest reports.
    fn today(&self, assumptions: &Assumptions) -> Option<Valued> {
        let newest = |company: &Company| Some(company.income.table.rows.first()?[0].clone());
        let year = newest(&self.annual);
        // Foreign companies may have no quarters, or not all four.
        let quarter = newest(&self.quarterly).filter(|date| {
            Some(date) >= year.as_ref() && self.quarterly.free_cash_flow(date).is_some()
        });
        let (company, date) = match quarter {
            Some(date) => (&self.quarterly, date),
            None => (&self.annual, year?),
        };
        let day = self.market.prices.last().map(|price| price.date);
        let day = day.or_else(|| date.parse().ok())?;
        let mut valued = self.value(company, &date, day, assumptions);
        valued.date = day.to_string();
        Some(valued)
    }
}

/// Works out the annual and the quarterly table. The first row of both is for
/// today, and the others show what the same method gave in the past.
/// Also returns today's valuation, with what went into it.
pub fn compute(inputs: &Inputs, assumptions: &Assumptions) -> (Report, Option<Valued>) {
    let figures = Figures {
        annual: Company::new(inputs, Period::Annual),
        quarterly: Company::new(inputs, Period::Quarterly),
        market: Market::new(inputs),
    };
    let today = figures.today(assumptions);
    // These two are about the company as it is now.
    let in_the_past = Assumptions {
        amount: None,
        growth: None,
        ..assumptions.clone()
    };
    let tables = [&figures.annual, &figures.quarterly].map(|company| {
        let past = company.income.table.rows.iter().filter_map(|row| {
            let day = row[0].parse().ok()?;
            let valued = figures.value(company, &row[0], day, &in_the_past);
            let is_new = today.as_ref().is_none_or(|today| row[0] < today.date);
            is_new.then(|| valued.row())
        });
        Table {
            columns: COLUMNS.map(String::from).to_vec(),
            rows: today.iter().map(Valued::row).chain(past).collect(),
        }
    });
    let tables = tables.into();
    (Report { tables }, today)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{report::PER_LISTED_SHARE, splits::Split};

    /// The default rates with other growth.
    fn rates(growth: f64, long_growth: f64, required_return: f64) -> Rates {
        Rates {
            growth,
            long_growth,
            required_return,
        }
    }

    /// Whether two numbers are the same but for rounding.
    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6 * b.abs().max(1.0)
    }

    /// At a constant rate there is a short formula to compare with: the cash of
    /// the next year divided by the return minus the growth.
    #[test]
    fn steady_growth_is_a_perpetuity() {
        let flat = fair_value(100.0, rates(0.0, 0.0, 10.0)).unwrap();
        assert!(close(flat.total, 1000.0));
        assert!(close(flat.later, 1000.0 / 1.1_f64.powi(10)));
        let growing = fair_value(100.0, rates(2.5, 2.5, 9.0)).unwrap();
        assert!(close(growing.total, 102.5 / 0.065));
    }

    /// Checked by hand, year by year: growth of 10% for five years, then 8, 6,
    /// 4, 2 and 0.
    #[test]
    fn growth_fades() {
        let mut sum = 0.0;
        let mut cash = 100.0;
        for (i, growth) in [10, 10, 10, 10, 10, 8, 6, 4, 2, 0].into_iter().enumerate() {
            cash *= 1.0 + f64::from(growth) / 100.0;
            sum += cash / 1.1_f64.powi(i as i32 + 1);
        }
        let later = cash / 0.1 / 1.1_f64.powi(10);
        let value = fair_value(100.0, rates(10.0, 0.0, 10.0)).unwrap();
        assert!(close(value.total, sum + later), "{value:?}");
        assert!(close(value.later, later));
    }

    /// No cash has no value, and a return close to the final growth gives no
    /// sensible one.
    #[test]
    fn values_that_do_not_exist() {
        assert_eq!(fair_value(0.0, rates(5.0, 2.5, 9.0)), None);
        assert_eq!(fair_value(-1.0, rates(5.0, 2.5, 9.0)), None);
        assert_eq!(fair_value(1.0, rates(5.0, 2.5, 3.4)), None);
        assert!(fair_value(1.0, rates(5.0, 2.5, 3.5)).is_some());
    }

    /// Putting what the price implies back into the DCF gives the price again.
    #[test]
    fn the_inverse_leads_back() {
        let start = rates(5.0, 2.5, 9.0);
        for price in [500.0, 2000.0, 10_000.0] {
            let growth = implied_growth(100.0, start, price).unwrap();
            let again = fair_value(100.0, Rates { growth, ..start }).unwrap();
            assert!(close(again.total, price), "{growth}");
        }
        let required_return = implied_return(100.0, start, 3000.0).unwrap();
        let again = Rates {
            required_return,
            ..start
        };
        assert!(close(fair_value(100.0, again).unwrap().total, 3000.0));
        // A price that no growth up to 100% would justify.
        assert_eq!(implied_growth(1.0, start, 1e12), None);
        assert_eq!(implied_return(1.0, start, 1e12), None);
        assert_eq!(implied_growth(-1.0, start, 100.0), None);
    }

    /// Makes a table from lines of values with commas between them.
    fn table(columns: &str, rows: &[String]) -> Table {
        let split = |line: &str| line.split(',').map(String::from).collect::<Vec<_>>();
        Table {
            columns: split(columns),
            rows: rows.iter().map(|row| split(row)).collect(),
        }
    }

    /// The reports of a made-up company.
    struct Reports {
        income: Report,
        balance: Report,
        cash_flow: Report,
        shares: Report,
        prices: Report,
        rates: Report,
        splits: Vec<Split>,
    }

    /// Revenue grew by 10% a year, and 20% of it became free cash, of which
    /// half was paid out in shares. There are 10 shares, at 50 dollars.
    fn reports(quarters: bool) -> Reports {
        let years: Vec<String> = (2019..=2025)
            .rev()
            .map(|year| format!("{year}-12-31"))
            .collect();
        let revenue = |i: usize| 1000.0 / 1.1_f64.powi(i as i32);
        let yearly = |line: &dyn Fn(f64) -> String| -> Vec<String> {
            let lines = years.iter().enumerate();
            lines
                .map(|(i, date)| format!("{date},{}", line(revenue(i))))
                .collect()
        };
        // The last four quarters bring twice as much as the last year.
        let dates = ["2026-09-30", "2026-06-30", "2026-03-31", "2025-12-31"];
        let quarterly = |line: &str| -> Vec<String> {
            let dates = dates.iter().filter(|_| quarters);
            dates.map(|date| format!("{date},{line}")).collect()
        };
        let report = |columns: &str, yearly: Vec<String>, quarterly: Vec<String>| {
            let columns = format!("fiscalDateEnding,{columns}");
            Report {
                tables: vec![table(&columns, &yearly), table(&columns, &quarterly)],
            }
        };
        Reports {
            income: report(
                "totalRevenue",
                yearly(&|revenue| revenue.to_string()),
                quarterly("500"),
            ),
            balance: report(
                "totalAssets,totalCurrentAssets",
                yearly(&|_| "10,5".into()),
                Vec::new(),
            ),
            cash_flow: report(
                "operatingCashflow,capitalExpenditures,stockBasedCompensation",
                yearly(&|r| format!("{},{},{}", r * 0.3, r * 0.1, r * 0.1)),
                quarterly("150,50,50"),
            ),
            shares: report(
                &format!("filed,{PER_LISTED_SHARE},sharesDiluted"),
                yearly(&|_| "2026-02-01,1,10".into()),
                quarterly("2026-02-01,1,10"),
            ),
            prices: Report {
                tables: vec![table(
                    "date,close",
                    &["2026-12-23,50".into(), "2025-12-31,40".into()],
                )],
            },
            rates: Report {
                tables: vec![table("date,perDollar", &["2026-12-21,8".into()])],
            },
            splits: Vec::new(),
        }
    }

    impl Reports {
        /// Works out the valuation of the company.
        fn compute(&self, assumptions: &Assumptions) -> (Report, Option<Valued>) {
            let inputs = Inputs {
                income: &self.income,
                balance: &self.balance,
                cash_flow: &self.cash_flow,
                eps: &self.shares,
                shares: &self.shares,
                splits: Some(self.splits.clone()),
                prices: Some(&self.prices),
                rates: Some(&self.rates),
            };
            compute(&inputs, assumptions)
        }

        /// Today's valuation.
        fn today(&self, assumptions: &Assumptions) -> Valued {
            self.compute(assumptions).1.unwrap()
        }
    }

    /// The figure in a row of a report.
    fn get(report: &Report, period: Period, row: usize, column: &str) -> String {
        let table = report.table(period);
        table.rows[row][table.columns.iter().position(|c| c == column).unwrap()].clone()
    }

    /// The first row uses the last four quarters and today's price. Those below
    /// only use what was known at their date.
    #[test]
    fn today_and_the_past() {
        let company = reports(true);
        let (report, today) = company.compute(&Assumptions::default());
        let today = today.unwrap();
        assert_eq!(today.cash, Some(200.0)); // 4 x (150 - 50 - 50)
        assert_eq!(today.cash_from, CashFrom::Quarters);
        assert!(close(today.rates.growth, 10.0), "{:?}", today.rates);
        assert!(!today.is_lender);

        let expected = fair_value(200.0, today.rates).unwrap();
        let first = |column| get(&report, Period::Annual, 0, column);
        assert_eq!(first("fiscalDateEnding"), "2026-12-23");
        assert_eq!(
            first("fair_value_per_share"),
            decimals((expected.total * 10.0).round() / 100.0)
        );
        assert_eq!(first("share_price"), "50");
        assert_eq!(first("revenue_growth_3_years_pct"), "10");
        assert_eq!(first("required_return_pct"), "9");
        // It is the same whether years or quarters follow.
        let rows = |period| &report.table(period).rows;
        assert_eq!(rows(Period::Annual)[0], rows(Period::Quarterly)[0]);
        assert_eq!(rows(Period::Annual).len(), 8);

        let past = |row, column| get(&report, Period::Annual, row, column);
        assert_eq!(past(1, "fiscalDateEnding"), "2025-12-31");
        assert_eq!(past(1, "starting_cash_flow"), "100");
        assert_eq!(past(1, "share_price"), "40");
        assert_eq!(past(4, "revenue_growth_3_years_pct"), "10"); // 2022
        assert_eq!(past(4, "revenue_growth_5_years_pct"), "");
        assert_eq!(past(6, "assumed_growth_pct"), "5"); // unknown in 2020
        assert_eq!(past(2, "fair_value_per_share"), ""); // no price that year
    }

    /// Changes count, but growth and a typed amount only for today.
    #[test]
    fn assumptions_replace_the_defaults() {
        let company = reports(false);
        let with = |change: fn(&mut Assumptions)| {
            let mut assumptions = Assumptions::default();
            change(&mut assumptions);
            company.compute(&assumptions)
        };
        // Without quarters, the last fiscal year is the newest.
        let year = with(|_| {}).1.unwrap();
        assert_eq!((year.cash, year.cash_from), (Some(100.0), CashFrom::Year));
        let gross = with(|a| a.ignore_share_pay = true).1.unwrap();
        assert_eq!(gross.cash, Some(200.0));
        let average = with(|a| a.use_average = true).1.unwrap();
        assert!(close(average.cash.unwrap(), 100.0));
        assert_eq!(average.cash_from, CashFrom::Average);

        let (report, today) = with(|a| {
            a.amount = Some(70.0);
            a.growth = Some(20.0);
            a.required_return = Some(12.0);
        });
        let today = today.unwrap();
        assert_eq!((today.cash, today.cash_from), (Some(70.0), CashFrom::Typed));
        assert_eq!(today.rates, rates(20.0, 2.5, 12.0));
        let past = |column| get(&report, Period::Annual, 1, column);
        assert_eq!(past("starting_cash_flow"), "100");
        assert_eq!(past("assumed_growth_pct"), "10");
        assert_eq!(past("required_return_pct"), "12");
        // A share's fair value at other rates, as in the table of them.
        let at = today.at(rates(0.0, 0.0, 10.0)).unwrap();
        assert!(close(at, 70.0));
    }

    /// A year without cash is replaced by the average, if that is above zero.
    #[test]
    fn negative_cash_flow_falls_back_to_the_average() {
        let mut company = reports(false);
        company.cash_flow.tables[0].rows[0][2] = "900".into(); // investments
        company.income.tables[0].rows.truncate(3);
        let average = company.today(&Assumptions::default());
        // Margins of -70%, 10% and 10% of sales of 1000.
        assert_eq!(average.cash_from, CashFrom::AverageInstead);
        assert!(close(average.cash.unwrap(), -500.0 / 3.0));
        let (report, _) = company.compute(&Assumptions::default());
        assert_eq!(get(&report, Period::Annual, 0, "fair_value_per_share"), "");
        assert_eq!(get(&report, Period::Annual, 0, "implied_growth_pct"), "");

        // An unknown figure is not the same as none.
        company.cash_flow.tables[0].rows[0][2].clear();
        let unknown = company.today(&Assumptions::default());
        assert_eq!((unknown.cash, unknown.cash_from), (None, CashFrom::Nowhere));
        assert_eq!(unknown.price, Some(50.0));
    }

    /// A split changes nothing about the value of the company. A bank has no
    /// current assets.
    #[test]
    fn splits_and_banks() {
        let mut company = reports(false);
        let before = company.today(&Assumptions::default());
        company.splits = vec![Split {
            date: "2026-06-01".parse().unwrap(),
            factor: 2.0,
        }];
        let after = company.today(&Assumptions::default());
        let value = |valued: &Valued| valued.at(valued.rates).unwrap();
        assert!(close(value(&after) * 2.0, value(&before)));

        for row in &mut company.balance.tables[0].rows {
            row[2].clear();
        }
        assert!(company.today(&Assumptions::default()).is_lender);
    }

    /// The fair value is in dollars and for a listed share, like the price.
    #[test]
    fn foreign_companies() {
        let mut company = reports(false);
        let domestic = company.today(&Assumptions::default());
        // The same amounts in kroner, of which a dollar buys 8. A listed share
        // stands for two others.
        for table in &mut company.income.tables {
            table.columns.push("reportedCurrency".into());
            table.rows.iter_mut().for_each(|row| row.push("DKK".into()));
        }
        for row in &mut company.shares.tables[0].rows {
            row[2] = "2".into();
        }
        let foreign = company.today(&Assumptions::default());
        let value = |valued: &Valued| valued.at(valued.rates).unwrap();
        assert!(close(value(&foreign), value(&domestic) * 2.0 / 8.0));
        company.rates.tables[0].rows.clear();
        let unknown = company.today(&Assumptions::default());
        assert_eq!(unknown.at(unknown.rates), None);
    }
}
