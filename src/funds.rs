//! Facts about a fund: those from its filings, and its yield, which is worked
//! out from prices and dividends.

// chrono: `Days` is a number of days, to add to or take from a date.
use chrono::{Days, NaiveDate};

use crate::{
    api::Source,
    report::{Period, ReportKind, Table, number},
    series::Point,
    symbols::Symbols,
};

/// One fact, such as the expense ratio.
#[derive(Debug, Clone, PartialEq)]
pub struct Fact {
    /// The name in the files. `terms::explain` knows what it means.
    pub field: String,
    /// Empty if it is not known. `source` then says why.
    pub value: String,
    pub source: String,
}

/// The facts about a fund in the order of the screen. Empty until its filings
/// are here.
pub fn facts(id: &str, symbols: &Symbols) -> Vec<Fact> {
    let get = |kind| {
        Some(
            symbols
                .reports
                .get(&(id.to_string(), kind))?
                .report
                .table(Period::Annual),
        )
    };
    let Some(table) = get(ReportKind::EtfFacts) else {
        return Vec::new();
    };
    let mut facts: Vec<Fact> = table
        .rows
        .iter()
        .filter(|row| row[0] != "name")
        .map(|row| Fact {
            field: row[0].clone(),
            value: row[1].clone(),
            source: row[2].clone(),
        })
        .collect();

    // These are always listed, as people look for them.
    let mut insert = |at: usize, field: &str, value: String, source: String| {
        if facts.iter().all(|fact| fact.field != field) {
            let field = field.into();
            let fact = Fact {
                field,
                value,
                source,
            };
            facts.insert(at.min(facts.len()), fact);
        }
    };
    let none = String::new;
    insert(
        0,
        "expense_ratio_pct",
        none(),
        "Not found in its filings".into(),
    );
    let key = (id.to_string(), ReportKind::Dividends);
    let found = get(ReportKind::Prices).map(|prices| {
        let dividends = symbols.reports.table(&key, Period::Annual);
        distribution_yield(&dividends.map(|t| t.points(1)).unwrap_or_default(), prices)
    });
    let (value, source) = match found {
        Some(Some((percent, source))) => (format!("{percent:.2}"), source),
        Some(None) => (none(), "There is not yet a year of prices".into()),
        None if symbols.reports.is_loading(&key) => (none(), "Loading prices...".into()),
        None if !symbols.has(Source::Tiingo) => (none(), Source::Tiingo.setup().into()),
        None => {
            let problem = symbols.reports.problem(&key).unwrap_or("No prices loaded");
            (none(), problem.into())
        }
    };
    insert(1, "distribution_yield_pct", value, source);
    insert(
        2,
        "duration_years",
        none(),
        "Only funds with many bonds report it".into(),
    );
    facts
}

/// The payments of a year in percent of the last price, and what that is based
/// on. `dividends` are in today's shares, oldest first.
///
/// Payment days move a little, so a year can seem to have 13 monthly payments.
/// To avoid that, this counts as many payments as their usual distance makes
/// for a year.
fn distribution_yield(dividends: &[Point], prices: &Table) -> Option<(f64, String)> {
    let last = prices.rows.first()?;
    let (today, price): (NaiveDate, f64) = (last[0].parse().ok()?, number(&last[1])?);
    let first: NaiveDate = prices.rows.last()?[0].parse().ok()?;
    let has_year = first <= today - Days::new(365);

    let latest = &dividends[dividends.len().saturating_sub(7)..];
    let mut gaps: Vec<i64> = latest
        .windows(2)
        .map(|pair| (pair[1].date - pair[0].date).num_days())
        .collect();
    gaps.sort();
    let per_year = match gaps.get(gaps.len() / 2) {
        Some(&days) => (365.0 / days.max(1) as f64).round().max(1.0) as usize,
        None => 1,
    };
    let recent = dividends.iter().rev();
    let recent = recent.take_while(|p| p.date > today - Days::new(400));
    let paid: Vec<f64> = recent.take(per_year).map(|p| p.value).collect();
    if price <= 0.0 || (!has_year && paid.len() < per_year) || (!has_year && gaps.is_empty()) {
        return None;
    }
    let count = match paid.len() {
        0 => "No payments".into(),
        1 => "1 payment".into(),
        n => format!("{n} payments"),
    };
    let source = format!("{count} in a year, price of {today}");
    Some((paid.iter().sum::<f64>() / price * 100.0, source))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Prices of 100 from the first to the last date.
    fn prices(first: &str, last: &str) -> Table {
        let row = |date: &str| vec![date.to_string(), "100".to_string()];
        Table {
            columns: vec!["date".into(), "close".into()],
            rows: vec![row(last), row(first)],
        }
    }

    /// Payments of 1 on these dates.
    fn paid(dates: &[&str]) -> Vec<Point> {
        let point = |date: &&str| Point {
            date: date.parse().unwrap(),
            value: 1.0,
        };
        dates.iter().map(point).collect()
    }

    /// Five quarterly payments within 365 days still count as four.
    #[test]
    fn a_year_of_payments() {
        let dates = [
            "2025-09-22",
            "2025-12-22",
            "2026-03-23",
            "2026-06-22",
            "2026-09-21",
            "2026-12-21",
        ];
        let prices = prices("2020-01-02", "2026-12-21");
        let (percent, source) = distribution_yield(&paid(&dates), &prices).unwrap();
        assert_eq!(percent, 4.0);
        assert_eq!(source, "4 payments in a year, price of 2026-12-21");
    }

    /// No payments is a yield of 0, but only if there was time to pay some.
    #[test]
    fn funds_that_pay_nothing_and_new_funds() {
        let old = prices("2020-01-02", "2026-12-21");
        let new = prices("2026-10-01", "2026-12-21");
        assert_eq!(distribution_yield(&[], &old).unwrap().0, 0.0);
        assert!(distribution_yield(&[], &new).is_none());
        let two = paid(&["2026-11-02", "2026-12-01"]);
        assert!(distribution_yield(&two, &new).is_none());
        // Once a year, as some foreign stock funds do.
        let yearly = paid(&["2024-12-20", "2025-12-19", "2026-12-18"]);
        assert_eq!(distribution_yield(&yearly, &old).unwrap().0, 1.0);
        // The last payment was years ago.
        assert_eq!(
            distribution_yield(&paid(&["2021-12-20"]), &old).unwrap().0,
            0.0
        );
    }
}
