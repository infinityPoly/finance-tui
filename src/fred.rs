//! FRED API client. Requests run on a worker thread so the UI never blocks.

use std::{
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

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
    Search { id: u64, text: String },
    Load { series_id: String },
}

/// Errors are display-ready text that never contains the API key.
pub enum Response {
    Search { id: u64, result: Result<Vec<SeriesMeta>, String> },
    Load { series_id: String, result: Result<Vec<Point>, String> },
}

pub fn spawn_worker(api_key: String) -> (Sender<Request>, Receiver<Response>) {
    let (request_tx, request_rx) = channel();
    let (response_tx, response_rx) = channel();
    thread::spawn(move || {
        let client = Client::new(api_key);
        for request in request_rx {
            let response = match request {
                Request::Search { id, text } => {
                    Response::Search { id, result: client.search(&text).map_err(|e| client.describe(&e)) }
                }
                Request::Load { series_id } => {
                    let result = client.observations(&series_id).map_err(|e| client.describe(&e));
                    Response::Load { series_id, result }
                }
            };
            if response_tx.send(response).is_err() {
                break;
            }
        }
    });
    (request_tx, response_rx)
}

struct Client {
    agent: ureq::Agent,
    api_key: String,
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

impl Client {
    fn new(api_key: String) -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .http_status_as_error(false)
            .build();
        Self { agent: config.into(), api_key }
    }

    fn search(&self, text: &str) -> Result<Vec<SeriesMeta>> {
        let params = [("search_text", text), ("limit", "50"), ("order_by", "search_rank"), ("sort_order", "desc")];
        let mut found = self.get::<SearchBody>("series/search", &params)?.seriess;
        // An exact ID match should come first; the stable sort keeps the rest in order.
        found.sort_by_key(|s| !s.id.eq_ignore_ascii_case(text));
        Ok(found)
    }

    fn observations(&self, series_id: &str) -> Result<Vec<Point>> {
        let body: ObservationsBody = self.get("series/observations", &[("series_id", series_id)])?;
        parse_observations(body)
    }

    fn get<T: DeserializeOwned>(&self, path: &str, params: &[(&str, &str)]) -> Result<T> {
        let mut request = self
            .agent
            .get(format!("{BASE_URL}/{path}"))
            .query("api_key", &self.api_key)
            .query("file_type", "json");
        for (name, value) in params {
            request = request.query(name, value);
        }
        let mut response = request.call()?;
        let status = response.status();
        if status == 429 {
            bail!("FRED rate limit reached; wait a minute and try again");
        }
        if !status.is_success() {
            match response.body_mut().read_json::<ErrorBody>() {
                Ok(body) => bail!("FRED: {}", body.error_message),
                Err(_) => bail!("FRED returned HTTP {}", status.as_u16()),
            }
        }
        response.body_mut().read_json().context("unexpected response from FRED")
    }

    fn describe(&self, error: &anyhow::Error) -> String {
        redact(&format!("{error:#}"), &self.api_key)
    }
}

fn parse_observations(body: ObservationsBody) -> Result<Vec<Point>> {
    body.observations
        .into_iter()
        .filter(|o| o.value != ".") // FRED's marker for a missing value
        .map(|o| {
            let value = o.value.parse().with_context(|| format!("bad value {:?}", o.value))?;
            Ok(Point { date: o.date, value })
        })
        .collect()
}

/// Request URLs carry the API key, so drop URLs and any copy of the key.
/// Also collapses whitespace, since errors are shown on one line.
fn redact(message: &str, api_key: &str) -> String {
    message
        .split_whitespace()
        .map(|word| if word.contains("://") { "<url>".to_string() } else { word.replace(api_key, "<key>") })
        .collect::<Vec<_>>()
        .join(" ")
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
        assert_eq!(points.iter().map(|p| p.value).collect::<Vec<_>>(), [1.5, -2.0]);
    }

    #[test]
    fn errors_never_show_the_key() {
        let text = redact("GET https://x.org/a?api_key=abc123&b=1 failed:\n key abc123 bad", "abc123");
        assert_eq!(text, "GET <url> failed: key <key> bad");
    }
}
