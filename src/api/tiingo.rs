//! Tiingo: symbol search, and end-of-day closing prices with the splits and
//! dividends behind them. One request brings a stock's whole history.

use std::{
    sync::mpsc::{Receiver, Sender},
    time::Duration,
};

// anyhow: errors with a message. serde: reads Tiingo's JSON answers.
use anyhow::{Context, Result, bail};
use serde::Deserialize;

use super::{Failure, Http, NewReports, Request, Response, Source, Symbol, handle_reports};
use crate::{
    pattern::Pattern,
    report::{Report, ReportKind, Table, number},
    splits::decimals,
};

/// Where to get prices. The symbol and `/prices` come after it.
const URL: &str = "https://api.tiingo.com/tiingo/daily";
/// Where to search for symbols.
const SEARCH_URL: &str = "https://api.tiingo.com/tiingo/utilities/search";
/// The free plan allows 50 requests an hour, so there is no hurry.
const GAP: Duration = Duration::from_millis(500);
/// The message when the hourly limit is reached. `spawn` also recognizes the
/// error by it, to stop sending more.
const LIMIT_ERROR: &str = "Tiingo's request limit is reached; try again in an hour";

/// Starts the thread that searches symbols and gets prices.
pub fn spawn(api_key: String) -> (Sender<Request>, Receiver<Response>) {
    let http = Http::new("token", api_key);
    super::spawn_worker(GAP, move |request| {
        let failure = |error: anyhow::Error| Failure {
            limited: error.to_string() == LIMIT_ERROR,
            message: http.describe(&error),
        };
        match request {
            Request::Search { id, text } => Response::Search {
                source: Source::Tiingo,
                id,
                result: search(&http, &text).map_err(failure),
            },
            request => handle_reports(Source::Tiingo, request, |symbol| {
                fetch(&http, symbol).map_err(failure)
            }),
        }
    })
}

/// Asks Tiingo for symbols and names that contain a text. It does not know `*`,
/// so then this asks for the longest part, and picks from the first 100 results.
/// `SecNames` finds more.
fn search(http: &Http, text: &str) -> Result<Vec<Symbol>> {
    let pattern = Pattern::new(text);
    let query = if pattern.has_star() {
        pattern.longest()
    } else {
        text
    };
    let (status, body) = http.get(SEARCH_URL, &[("query", query), ("limit", "100")])?;
    check(status)?;
    let mut found = parse_search(&body, text)?;
    if pattern.has_star() {
        found.retain(|s| pattern.matches(&s.name) || pattern.matches(&s.id));
    }
    Ok(found)
}

/// Turns an HTTP status other than 200 into an error that the user can
/// understand. `Result<()>` has no data when all is well.
fn check(status: u16) -> Result<()> {
    match status {
        200 => Ok(()),
        401 | 403 => bail!("Tiingo did not accept TIINGO_KEY"),
        429 => bail!(LIMIT_ERROR),
        _ => bail!("Tiingo returned HTTP {status}"),
    }
}

/// One result as Tiingo sends it. An `Option` may be missing or `null` in the
/// JSON. `rename_all` matches `asset_type` with Tiingo's `assetType`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Found {
    ticker: String,
    name: Option<String>,
    asset_type: Option<String>,
    is_active: Option<bool>,
    country_code: Option<String>,
}

/// Keeps what is listed in the US, as the other sources know nothing else.
fn parse_search(body: &str, text: &str) -> Result<Vec<Symbol>> {
    let found: Vec<Found> =
        serde_json::from_str(body).context("unexpected search answer from Tiingo")?;
    let mut symbols: Vec<Symbol> = Vec::new();
    for item in found {
        if item.is_active == Some(false) || item.country_code.as_deref() != Some("US") {
            continue;
        }
        let kind = match item.asset_type.unwrap_or_default() {
            kind if kind == "Stock" => "Equity".into(),
            kind => kind,
        };
        let symbol = Symbol {
            id: item.ticker.to_uppercase(),
            name: item.name.unwrap_or_default().trim().into(),
            kind,
            region: "United States".into(),
            currency: "USD".into(),
        };
        // Some funds are listed twice, once wrongly as a stock.
        match symbols.iter_mut().find(|s| s.id == symbol.id) {
            Some(known) if known.is_equity() => *known = symbol,
            Some(_) => {}
            None => symbols.push(symbol),
        }
    }
    symbols.sort_by_key(|s| !s.id.eq_ignore_ascii_case(text)); // stable
    Ok(symbols)
}

/// Downloads a symbol's whole history in one request.
fn fetch(http: &Http, symbol: &str) -> Result<NewReports> {
    // It becomes part of the address.
    if !symbol
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.'))
    {
        bail!("{symbol:?} is not a valid symbol");
    }
    let params = [
        ("startDate", "1900-01-01"),
        ("format", "csv"),
        ("columns", "date,close,divCash,splitFactor"),
    ];
    let (status, body) = http.get(&format!("{URL}/{symbol}/prices"), &params)?;
    if status == 404 {
        bail!("Tiingo has no prices for {symbol}");
    }
    check(status)?;
    parse(&body)
}

/// Splits Tiingo's table into three reports: prices, dividends and splits.
///
/// The csv package reads it, and takes care of quotes and line ends.
fn parse(body: &str) -> Result<NewReports> {
    let mut reader = csv::Reader::from_reader(body.as_bytes());
    let headers = reader.headers()?.clone();
    let column = |name: &str| {
        headers.iter().position(|h| h == name).with_context(|| {
            let start: String = body.chars().take(150).collect();
            format!("unexpected answer from Tiingo: {start}")
        })
    };
    let columns = [
        column("date")?,
        column("close")?,
        column("divCash")?,
        column("splitFactor")?,
    ];

    let new = |names: [&str; 2]| Table {
        columns: names.map(String::from).to_vec(),
        rows: Vec::new(),
    };
    let mut prices = new(["date", "close"]);
    let mut dividends = new(["ex_dividend_date", "amount"]);
    let mut splits = new(["effective_date", "split_factor"]);
    for record in reader.records() {
        let record = record?;
        let [date, close, dividend, split] = columns.map(|c| record.get(c).unwrap_or_default());
        let date = date.get(..10).unwrap_or(date).to_string();
        if let Some(amount) = number(dividend).filter(|amount| *amount > 0.0) {
            dividends.rows.push(vec![date.clone(), decimals(amount)]);
        }
        if let Some(factor) = number(split).filter(|factor| *factor > 0.0 && *factor != 1.0) {
            splits.rows.push(vec![date.clone(), decimals(factor)]);
        }
        prices.rows.push(vec![date, close.to_string()]);
    }
    if prices.rows.is_empty() {
        bail!("Tiingo has no prices for this symbol");
    }
    let report = |mut table: Table| {
        table.rows.sort_by(|a, b| b[0].cmp(&a[0])); // newest first
        Report {
            tables: vec![table],
        }
    };
    Ok(vec![
        (ReportKind::Prices, report(prices)),
        (ReportKind::Dividends, report(dividends)),
        (ReportKind::Splits, report(splits)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only days with a dividend or a split go into those reports, newest
    /// first.
    #[test]
    fn prices_with_a_dividend_and_a_split() {
        let reports = parse(
            "date,close,divCash,splitFactor\n2014-06-06,645.57,0.0,1.0\n\
             2014-06-09,93.7,0.0,7.000007000007001\n2014-08-07,94.48,0.47,1.0\n",
        )
        .unwrap();
        let rows = |i: usize| reports[i].1.tables[0].rows.clone();
        assert_eq!(rows(0)[0], ["2014-08-07", "94.48"]);
        assert_eq!(rows(0).len(), 3);
        assert_eq!(rows(1), [["2014-08-07", "0.47"]]);
        assert_eq!(rows(2), [["2014-06-09", "7"]]);
    }

    /// Foreign, inactive and double entries are left out.
    #[test]
    fn searches_find_us_listings_once_and_the_exact_ticker_first() {
        let item = |ticker: &str, kind: &str, country: &str, active: bool| {
            format!(
                r#"{{"ticker": "{ticker}", "name": "{ticker} Inc ", "assetType": "{kind}",
                    "isActive": {active}, "countryCode": "{country}", "permaTicker": null}}"#
            )
        };
        let body = [
            item("IOSX", "Stock", "US", true),
            item("IOSX", "ETF", "US", true),
            item("AAPL", "Stock", "CA", true),
            item("OLD", "Stock", "US", false),
            item("AAPL", "Stock", "US", true),
        ];
        let found = parse_search(&format!("[{}]", body.join(",")), "aapl").unwrap();
        let found: Vec<_> = found.iter().map(|s| (&*s.id, &*s.kind, &*s.name)).collect();
        assert_eq!(
            found,
            [("AAPL", "Equity", "AAPL Inc"), ("IOSX", "ETF", "IOSX Inc")]
        );
        assert!(parse_search("[]", "x").unwrap().is_empty());
        assert!(parse_search("oops", "x").is_err());
    }

    /// Tiingo may answer with a sentence in place of a table.
    #[test]
    fn other_answers_are_errors() {
        assert!(parse("You have run over your hourly request allocation.").is_err());
        assert!(parse("date,close,divCash,splitFactor\n").is_err());
    }
}
