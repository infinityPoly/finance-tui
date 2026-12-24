//! FRED: series search and observations.

use std::{
    sync::mpsc::{Receiver, Sender},
    time::Duration,
};

// anyhow: `bail!` returns an error at once, `anyhow!` makes one, and `context`
// adds a message to an error that comes from elsewhere.
use anyhow::{Context, Result, anyhow, bail};
// serde: `Deserialize` turns JSON into the structs below. `DeserializeOwned`
// means any type that can be read without borrowing from the text.
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::{Failure, Http, NewReports, Source, handle_reports};
use crate::{
    report::{Report, ReportKind, Table},
    series::Point,
};

/// The start of the address of every request.
const BASE_URL: &str = "https://api.stlouisfed.org/fred";

/// What FRED says about a series, apart from its values. The names of the
/// fields are those in FRED's JSON, so serde can match them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeriesMeta {
    pub id: String,
    pub title: String,
    pub units: String,
    pub units_short: String,
    pub frequency_short: String,
}

/// What the FRED tab asks the download thread to do.
pub enum Request {
    /// `id` lets the UI ignore answers to searches it has since replaced.
    Search {
        id: u64,
        text: String,
    },
    Load {
        series_id: String,
    },
}

/// Errors are display-ready text that never contains the API key.
pub enum Response {
    Search {
        id: u64,
        result: Result<Vec<SeriesMeta>, String>,
    },
    Load {
        series_id: String,
        result: Result<Vec<Point>, String>,
    },
}

/// Starts the thread that searches and loads series for the FRED tab. `move`
/// gives the closure its own `http`, as it runs on another thread.
pub fn spawn(api_key: String) -> (Sender<Request>, Receiver<Response>) {
    let http = Http::new("api_key", api_key);
    super::spawn_worker(Duration::ZERO, move |request| match request {
        Request::Search { id, text } => Response::Search {
            id,
            result: search(&http, &text).map_err(|e| http.describe(&e)),
        },
        Request::Load { series_id } => {
            let result = observations(&http, &series_id).map_err(|e| http.describe(&e));
            Response::Load { series_id, result }
        }
    })
}

/// Gets exchange rates on a thread of its own, for the ratios.
pub fn spawn_rates(api_key: String) -> (Sender<super::Request>, Receiver<super::Response>) {
    let http = Http::new("api_key", api_key);
    super::spawn_worker(Duration::ZERO, move |request| {
        handle_reports(Source::Fred, request, |currency| {
            exchange_rate(&http, currency).map_err(|error| Failure {
                message: http.describe(&error),
                limited: false,
            })
        })
    })
}

/// The daily series for a currency, and whether it gives the dollars for one
/// unit of the currency instead of the other way round.
fn rate_series(currency: &str) -> Option<(&'static str, bool)> {
    Some(match currency {
        "AUD" => ("DEXUSAL", true),
        "BRL" => ("DEXBZUS", false),
        "CAD" => ("DEXCAUS", false),
        "CHF" => ("DEXSZUS", false),
        "CNY" => ("DEXCHUS", false),
        "DKK" => ("DEXDNUS", false),
        "EUR" => ("DEXUSEU", true),
        "GBP" => ("DEXUSUK", true),
        "HKD" => ("DEXHKUS", false),
        "INR" => ("DEXINUS", false),
        "JPY" => ("DEXJPUS", false),
        "KRW" => ("DEXKOUS", false),
        "LKR" => ("DEXSLUS", false),
        "MXN" => ("DEXMXUS", false),
        "MYR" => ("DEXMAUS", false),
        "NOK" => ("DEXNOUS", false),
        "NZD" => ("DEXUSNZ", true),
        "SEK" => ("DEXSDUS", false),
        "SGD" => ("DEXSIUS", false),
        "THB" => ("DEXTHUS", false),
        "TWD" => ("DEXTAUS", false),
        "ZAR" => ("DEXSFUS", false),
        _ => return None,
    })
}

/// Downloads the rate of a currency, in the form of a report.
fn exchange_rate(http: &Http, currency: &str) -> Result<NewReports> {
    let (series, inverse) =
        rate_series(currency).ok_or_else(|| anyhow!("FRED has no daily rate for {currency}"))?;
    let table = rate_table(observations(http, series)?, inverse);
    let tables = vec![table];
    Ok(vec![(ReportKind::ExchangeRate, Report { tables })])
}

/// How much of a currency one dollar buys, newest first.
fn rate_table(points: Vec<Point>, inverse: bool) -> Table {
    let rows = points.iter().rev().filter(|p| p.value > 0.0).map(|p| {
        let value = if inverse { 1.0 / p.value } else { p.value };
        vec![p.date.to_string(), format!("{value:.6}")]
    });
    Table {
        rows: rows.collect(),
        columns: ["date", "perDollar"].map(String::from).to_vec(),
    }
}

/// The answer to a search. Parts of the JSON that are not named here are
/// ignored.
#[derive(Deserialize)]
struct SearchBody {
    seriess: Vec<SeriesMeta>, // sic: FRED's spelling
}

/// The answer to a request for a series' values.
#[derive(Deserialize)]
struct ObservationsBody {
    observations: Vec<Observation>,
}

/// One value. FRED sends it as text, as it may be missing.
#[derive(Deserialize)]
struct Observation {
    date: chrono::NaiveDate,
    value: String,
}

/// What FRED sends when something is wrong with a request.
#[derive(Deserialize)]
struct ErrorBody {
    error_message: String,
}

/// Finds up to 50 series, the best match first.
fn search(http: &Http, text: &str) -> Result<Vec<SeriesMeta>> {
    let params = [
        ("search_text", text),
        ("limit", "50"),
        ("order_by", "search_rank"),
        ("sort_order", "desc"),
    ];
    let mut found = get::<SearchBody>(http, "series/search", &params)?.seriess;
    // An exact ID match should come first; the stable sort keeps the rest in order.
    found.sort_by_key(|s| !s.id.eq_ignore_ascii_case(text));
    Ok(found)
}

/// Downloads all values of a series, oldest first.
fn observations(http: &Http, series_id: &str) -> Result<Vec<Point>> {
    parse_observations(get(
        http,
        "series/observations",
        &[("series_id", series_id)],
    )?)
}

/// Sends a request and reads the JSON answer as a `T`. The caller chooses `T`,
/// for example with `get::<SearchBody>`.
fn get<T: DeserializeOwned>(http: &Http, path: &str, params: &[(&str, &str)]) -> Result<T> {
    let params = [params, &[("file_type", "json")]].concat();
    let (status, body) = http.get(&format!("{BASE_URL}/{path}"), &params)?;
    match status {
        200..=299 => serde_json::from_str(&body).context("unexpected response from FRED"),
        429 => bail!("FRED rate limit reached; wait a minute and try again"),
        _ => match serde_json::from_str::<ErrorBody>(&body) {
            Ok(body) => bail!("FRED: {}", body.error_message),
            Err(_) => bail!("FRED returned HTTP {status}"),
        },
    }
}

/// Turns the text values into numbers. Collecting into a `Result` stops at the
/// first value that is not a number.
fn parse_observations(body: ObservationsBody) -> Result<Vec<Point>> {
    body.observations
        .into_iter()
        .filter(|o| o.value != ".") // FRED's marker for a missing value
        .map(|o| {
            let value = o
                .value
                .parse()
                .with_context(|| format!("bad value {:?}", o.value))?;
            Ok(Point {
                date: o.date,
                value,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Days without a value are left out, not counted as zero.
    #[test]
    fn skips_missing_values() {
        let json = r#"{"observations":[
            {"date":"2020-01-01","value":"1.5"},
            {"date":"2020-02-01","value":"."},
            {"date":"2020-03-01","value":"-2"}]}"#;
        let points = parse_observations(serde_json::from_str(json).unwrap()).unwrap();
        assert_eq!(
            points.iter().map(|p| p.value).collect::<Vec<_>>(),
            [1.5, -2.0]
        );
    }

    /// FRED gives some rates the other way round, such as dollars per euro.
    #[test]
    fn rates_are_what_a_dollar_buys() {
        let point = |date: &str, value| Point {
            date: date.parse().unwrap(),
            value,
        };
        let points = || vec![point("2025-12-30", 1.25), point("2025-12-31", 1.6)];
        assert_eq!(
            rate_table(points(), false).rows,
            [["2025-12-31", "1.600000"], ["2025-12-30", "1.250000"]]
        );
        // Euros come as dollars per euro.
        assert_eq!(rate_series("EUR"), Some(("DEXUSEU", true)));
        assert_eq!(
            rate_table(points(), true).rows[0],
            ["2025-12-31", "0.625000"]
        );
        assert_eq!(rate_series("XXX"), None);
    }
}
