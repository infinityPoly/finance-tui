//! FRED: series search and observations.

use std::{
    sync::mpsc::{Receiver, Sender},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::Http;
use crate::series::Point;

const BASE_URL: &str = "https://api.stlouisfed.org/fred";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeriesMeta {
    pub id: String,
    pub title: String,
    pub units: String,
    pub units_short: String,
    pub frequency_short: String,
}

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

#[derive(Deserialize)]
struct SearchBody {
    seriess: Vec<SeriesMeta>, // sic: FRED's spelling
}

#[derive(Deserialize)]
struct ObservationsBody {
    observations: Vec<Observation>,
}

#[derive(Deserialize)]
struct Observation {
    date: chrono::NaiveDate,
    value: String,
}

#[derive(Deserialize)]
struct ErrorBody {
    error_message: String,
}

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

fn observations(http: &Http, series_id: &str) -> Result<Vec<Point>> {
    parse_observations(get(
        http,
        "series/observations",
        &[("series_id", series_id)],
    )?)
}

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
}
