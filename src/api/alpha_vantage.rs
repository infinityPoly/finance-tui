//! Alpha Vantage: symbol search, stock prices, quotes and fundamentals.
//! Uses only endpoints that are free.

use std::{
    sync::mpsc::{Receiver, Sender},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Http;
use crate::{
    report::{Report, ReportKind, Table},
    series::Point,
};

const URL: &str = "https://www.alphavantage.co/query";
/// The free plan allows about one request a second.
const GAP: Duration = Duration::from_millis(1200);
/// Requests a day on the free plan.
pub const DAILY_LIMIT: u32 = 25;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Symbol {
    pub id: String,
    pub name: String,
    /// "Equity", "ETF" or "Mutual Fund".
    pub kind: String,
    pub region: String,
    pub currency: String,
}

impl Symbol {
    pub fn is_equity(&self) -> bool {
        self.kind.eq_ignore_ascii_case("equity")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Interval {
    Daily,
    #[default]
    Weekly,
    Monthly,
}

impl Interval {
    pub fn next(self) -> Self {
        match self {
            Interval::Weekly => Interval::Monthly,
            Interval::Monthly => Interval::Daily,
            Interval::Daily => Interval::Weekly,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Interval::Daily => "Daily",
            Interval::Weekly => "Weekly",
            Interval::Monthly => "Monthly",
        }
    }

    fn function(self) -> &'static str {
        match self {
            Interval::Daily => "TIME_SERIES_DAILY", // the adjusted version is premium
            Interval::Weekly => "TIME_SERIES_WEEKLY_ADJUSTED",
            Interval::Monthly => "TIME_SERIES_MONTHLY_ADJUSTED",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Quote {
    pub price: f64,
    pub change_percent: f64,
    pub date: String,
}

#[derive(Debug, PartialEq)]
pub enum Request {
    /// `id` lets the UI ignore answers to searches it has since replaced.
    Search {
        id: u64,
        text: String,
    },
    Prices {
        symbol: String,
        interval: Interval,
    },
    Quote {
        symbol: String,
    },
    Report {
        symbol: String,
        kind: ReportKind,
    },
}

/// Errors are display-ready text that never contains the API key.
pub enum Response {
    Search {
        id: u64,
        result: Result<Vec<Symbol>, String>,
    },
    Prices {
        symbol: String,
        interval: Interval,
        result: Result<Vec<Point>, String>,
    },
    Quote {
        symbol: String,
        result: Result<Quote, String>,
    },
    Report {
        symbol: String,
        kind: ReportKind,
        result: Result<Report, String>,
    },
}

pub fn spawn(api_key: String) -> (Sender<Request>, Receiver<Response>) {
    let http = Http::new("apikey", api_key);
    super::spawn_worker(GAP, move |request| handle(&http, request))
}

fn handle(http: &Http, request: Request) -> Response {
    let get = |params: &[(&str, &str)]| -> Result<Value> {
        let (status, body) = http.get(URL, params)?;
        if status != 200 {
            bail!("Alpha Vantage returned HTTP {status}");
        }
        parse_body(&body)
    };
    match request {
        Request::Search { id, text } => {
            let result = get(&[("function", "SYMBOL_SEARCH"), ("keywords", &text)])
                .and_then(|v| parse_search(&v));
            Response::Search {
                id,
                result: result.map_err(|e| http.describe(&e)),
            }
        }
        Request::Prices { symbol, interval } => {
            let result = get(&[("function", interval.function()), ("symbol", &symbol)])
                .and_then(|v| parse_prices(&v));
            Response::Prices {
                symbol,
                interval,
                result: result.map_err(|e| http.describe(&e)),
            }
        }
        Request::Quote { symbol } => {
            let result = get(&[("function", "GLOBAL_QUOTE"), ("symbol", &symbol)])
                .and_then(|v| parse_quote(&v));
            Response::Quote {
                symbol,
                result: result.map_err(|e| http.describe(&e)),
            }
        }
        Request::Report { symbol, kind } => {
            let result = get(&[("function", kind.function()), ("symbol", &symbol)])
                .and_then(|v| parse_report(&v, kind));
            Response::Report {
                symbol,
                kind,
                result: result.map_err(|e| http.describe(&e)),
            }
        }
    }
}

/// Alpha Vantage reports problems in the body of a successful response.
fn parse_body(body: &str) -> Result<Value> {
    let value: Value =
        serde_json::from_str(body).context("unexpected response from Alpha Vantage")?;
    if value.get("Error Message").is_some() {
        bail!("Alpha Vantage does not recognise this symbol");
    }
    if let Some(message) = ["Information", "Note"]
        .iter()
        .find_map(|key| value.get(key)?.as_str())
    {
        // The messages also advertise premium plans, so test for that last.
        let lower = message.to_lowercase();
        if lower.contains("per second") {
            bail!("Alpha Vantage is receiving requests too quickly; try again in a moment");
        } else if lower.contains("per day") {
            bail!(
                "Alpha Vantage's daily limit of {DAILY_LIMIT} free requests is used up; try again tomorrow"
            );
        } else if lower.contains("premium") {
            bail!("Alpha Vantage only offers this with a premium plan");
        }
        bail!("Alpha Vantage: {message}");
    }
    Ok(value)
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn parse_search(value: &Value) -> Result<Vec<Symbol>> {
    let matches = value
        .get("bestMatches")
        .and_then(Value::as_array)
        .context("unexpected search response")?;
    Ok(matches
        .iter()
        .map(|m| Symbol {
            id: text(m, "1. symbol").into(),
            name: text(m, "2. name").into(),
            kind: text(m, "3. type").into(),
            region: text(m, "4. region").into(),
            currency: text(m, "8. currency").into(),
        })
        .collect())
}

fn parse_prices(value: &Value) -> Result<Vec<Point>> {
    let days = value
        .as_object()
        .and_then(|o| o.iter().find(|(key, _)| key.contains("Time Series")))
        .and_then(|(_, days)| days.as_object())
        .context("no prices for this symbol")?;
    let mut points = days
        .iter()
        .map(|(date, day)| {
            let close = day
                .get("5. adjusted close")
                .or_else(|| day.get("4. close"))
                .and_then(Value::as_str);
            let value = close
                .context("a price is missing")?
                .parse()
                .context("a price is not a number")?;
            Ok(Point {
                date: date.parse().context("a date is not valid")?,
                value,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    points.sort_by_key(|p| p.date);
    Ok(points)
}

fn parse_quote(value: &Value) -> Result<Quote> {
    let quote = value
        .get("Global Quote")
        .context("unexpected quote response")?;
    Ok(Quote {
        price: text(quote, "05. price")
            .parse()
            .context("no quote for this symbol")?,
        change_percent: text(quote, "10. change percent")
            .trim_end_matches('%')
            .parse()
            .unwrap_or(0.0),
        date: text(quote, "07. latest trading day").into(),
    })
}

fn parse_report(value: &Value, kind: ReportKind) -> Result<Report> {
    let rows = |key: &str| -> Result<Vec<&Value>> {
        let rows = value.get(key).and_then(Value::as_array);
        Ok(rows
            .with_context(|| format!("no {} for this symbol", kind.label().to_lowercase()))?
            .iter()
            .collect())
    };
    let tables = match kind {
        ReportKind::IncomeStatement | ReportKind::BalanceSheet | ReportKind::CashFlow => {
            vec![
                table(&rows("annualReports")?),
                table(&rows("quarterlyReports")?),
            ]
        }
        ReportKind::Earnings => vec![
            table(&rows("annualEarnings")?),
            table(&rows("quarterlyEarnings")?),
        ],
        ReportKind::EarningsEstimates => {
            let (annual, quarterly): (Vec<_>, Vec<_>) = rows("estimates")?
                .into_iter()
                .partition(|row| text(row, "horizon").contains("year"));
            vec![table(&annual), table(&quarterly)]
        }
        ReportKind::SharesOutstanding | ReportKind::Dividends | ReportKind::Splits => {
            vec![table(&rows("data")?)]
        }
    };
    Ok(Report { tables })
}

/// Lines up JSON objects as rows, newest first. The date is always the
/// first field of each object.
fn table(objects: &[&Value]) -> Table {
    let mut columns: Vec<String> = Vec::new();
    for key in objects
        .iter()
        .filter_map(|o| o.as_object())
        .flat_map(|o| o.keys())
    {
        if !columns.contains(key) {
            columns.push(key.clone());
        }
    }
    let cell = |object: &Value, column: &String| match object.get(column) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) if s == "None" => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    };
    let mut rows: Vec<Vec<String>> = objects
        .iter()
        .map(|o| columns.iter().map(|c| cell(o, c)).collect())
        .collect();
    rows.sort_by(|a, b| b.first().cmp(&a.first())); // ISO dates sort as text
    Table { columns, rows }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::report::Period;

    #[test]
    fn errors_in_successful_responses() {
        let error = |body: Value| parse_body(&body.to_string()).unwrap_err().to_string();
        let limit = "We have detected your API key as ABC and our standard API rate limit is 25 requests per day. \
                     Please subscribe to any of the premium plans";
        assert!(error(json!({ "Information": limit })).contains("daily limit"));
        assert!(
            error(json!({"Information": "Thank you! This is a premium endpoint."}))
                .contains("premium plan")
        );
        assert!(error(json!({"Note": "Please send no more than 1 request per second (25 requests per day)"}))
            .contains("too quickly"));
        assert!(error(json!({"Error Message": "Invalid API call."})).contains("symbol"));
        assert!(error(json!({"Information": "Something new"})).contains("Something new"));
        assert!(parse_body("<html>").is_err());
    }

    #[test]
    fn unknown_messages_are_redacted_before_display() {
        let http = Http::new("apikey", "SECRETKEY".into());
        let error = parse_body(
            r#"{"Information": "Your key SECRETKEY is odd, see https://a.b/?k=SECRETKEY"}"#,
        );
        let shown = http.describe(&error.unwrap_err());
        assert!(!shown.contains("SECRETKEY"), "{shown}");
    }

    #[test]
    fn search_results() {
        let found = parse_search(&json!({"bestMatches": [{
            "1. symbol": "QQQ", "2. name": "Invesco QQQ Trust", "3. type": "ETF",
            "4. region": "United States", "8. currency": "USD"}]}))
        .unwrap();
        assert_eq!(found[0].id, "QQQ");
        assert!(!found[0].is_equity());
    }

    #[test]
    fn prices_prefer_the_adjusted_close() {
        let points = parse_prices(&json!({
            "Meta Data": {"2. Symbol": "IBM"},
            "Weekly Adjusted Time Series": {
                "2026-12-18": {"4. close": "100.0", "5. adjusted close": "98.5", "6. volume": "5"},
                "2026-12-11": {"4. close": "90.0", "5. adjusted close": "88.5", "6. volume": "5"}}}))
        .unwrap();
        assert_eq!(
            points.iter().map(|p| p.value).collect::<Vec<_>>(),
            [88.5, 98.5]
        );

        // In daily data, "5." is the volume.
        let daily =
            json!({"Time Series (Daily)": {"2026-12-18": {"4. close": "100.0", "5. volume": "7"}}});
        assert_eq!(parse_prices(&daily).unwrap()[0].value, 100.0);
        assert!(parse_prices(&json!({})).is_err());
    }

    #[test]
    fn quotes() {
        let quote = parse_quote(&json!({"Global Quote": {
            "05. price": "281.4400", "07. latest trading day": "2026-12-21", "10. change percent": "-1.7572%"}}))
        .unwrap();
        assert_eq!((quote.price, quote.change_percent), (281.44, -1.7572));
        assert!(parse_quote(&json!({"Global Quote": {}})).is_err());
    }

    #[test]
    fn statements_keep_field_order_and_blank_missing_values() {
        let value = json!({"symbol": "IBM",
            "annualReports": [
                {"fiscalDateEnding": "2024-12-31", "reportedCurrency": "USD", "totalRevenue": "62", "ebit": "None"},
                {"fiscalDateEnding": "2025-12-31", "reportedCurrency": "USD", "totalRevenue": "67", "ebit": null}],
            "quarterlyReports": []});
        let report = parse_report(&value, ReportKind::IncomeStatement).unwrap();
        let annual = report.table(Period::Annual);
        assert_eq!(
            annual.columns,
            [
                "fiscalDateEnding",
                "reportedCurrency",
                "totalRevenue",
                "ebit"
            ]
        );
        assert_eq!(annual.rows[0], ["2025-12-31", "USD", "67", ""]);
        assert_eq!(annual.fields(), [2]); // no currency, no all-missing EBIT
        assert_eq!(annual.currency(), Some("USD"));
        assert_eq!(
            annual.points(2).iter().map(|p| p.value).collect::<Vec<_>>(),
            [62.0, 67.0]
        );
        assert!(report.table(Period::Quarterly).rows.is_empty());
        assert!(parse_report(&json!({}), ReportKind::IncomeStatement).is_err());
    }

    #[test]
    fn estimates_split_by_horizon_and_single_tables() {
        let value = json!({"estimates": [
            {"date": "2027-12-31", "horizon": "fiscal year", "eps_estimate_average": "13"},
            {"date": "2027-03-31", "horizon": "fiscal quarter", "eps_estimate_average": "2"}]});
        let report = parse_report(&value, ReportKind::EarningsEstimates).unwrap();
        assert_eq!(report.table(Period::Annual).rows.len(), 1);
        assert_eq!(report.table(Period::Quarterly).rows[0][0], "2027-03-31");

        let splits = json!({"symbol": "IBM", "data": [{"effective_date": "1999-05-27", "split_factor": "2.0"}]});
        let report = parse_report(&splits, ReportKind::Splits).unwrap();
        assert_eq!(
            report.table(Period::Quarterly),
            report.table(Period::Annual)
        );
        // A company that never paid a dividend has an empty list, not an error.
        assert!(parse_report(&json!({"data": []}), ReportKind::Dividends).is_ok());
    }
}
