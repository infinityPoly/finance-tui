//! Talking to the data providers. Requests run on worker threads, one per
//! provider, so that neither the UI nor the other provider has to wait.

pub mod fred;
pub mod sec;
pub mod tiingo;

use std::{
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::{Duration, Instant},
};

// anyhow: `Result<T>` with an error type that any error turns into.
use anyhow::Result;

use crate::report::{Report, ReportKind};
// serde: lets a `Symbol` be saved in the session file, which is JSON.
use serde::{Deserialize, Serialize};

/// The largest answer to accept (20 MB), so that a faulty one cannot fill the
/// memory.
const MAX_BODY_BYTES: u64 = 20 * 1024 * 1024;

/// Where the data on stocks comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    Sec,
    Tiingo,
    /// Only for exchange rates here. In requests and reports, these have the
    /// currency in place of the symbol.
    Fred,
    /// The SEC's filings on funds.
    SecEtf,
    /// The SEC's 13F reports of investment firms. The "symbol" of a firm is its
    /// number at the SEC, such as `CIK1067983`.
    Sec13f,
    /// The SEC's lists of all funds and companies, for searches that Tiingo
    /// cannot do. It has no reports.
    SecNames,
}

impl Source {
    /// All sources, to go through them in a loop.
    pub const ALL: [Source; 6] = [
        Source::Sec,
        Source::Tiingo,
        Source::Fred,
        Source::SecEtf,
        Source::Sec13f,
        Source::SecNames,
    ];

    /// The name for messages.
    pub fn name(self) -> &'static str {
        match self {
            Source::Sec | Source::SecEtf | Source::Sec13f | Source::SecNames => "the SEC",
            Source::Tiingo => "Tiingo",
            Source::Fred => "FRED",
        }
    }

    /// The reports that one request brings.
    pub fn reports(self) -> &'static [ReportKind] {
        match self {
            Source::Sec => &[
                ReportKind::IncomeStatement,
                ReportKind::BalanceSheet,
                ReportKind::CashFlow,
                ReportKind::Eps,
                ReportKind::Shares,
            ],
            Source::Tiingo => &[
                ReportKind::Prices,
                ReportKind::Dividends,
                ReportKind::Splits,
            ],
            Source::Fred => &[ReportKind::ExchangeRate],
            Source::SecEtf => &[
                ReportKind::EtfFacts,
                ReportKind::EtfBreakdown,
                ReportKind::EtfHoldings,
            ],
            Source::Sec13f => &[ReportKind::FirmFacts, ReportKind::FirmHoldings],
            Source::SecNames => &[],
        }
    }

    /// What it has on a symbol, for messages such as "Loaded IBM prices".
    pub fn contents(self) -> &'static str {
        match self {
            Source::Sec => "reports",
            Source::Tiingo => "prices",
            Source::Fred => "exchange rate",
            Source::SecEtf => "fund data",
            Source::Sec13f => "13F holdings",
            Source::SecNames => "names",
        }
    }

    /// What to do when this source has not been set up.
    pub fn setup(self) -> &'static str {
        match self {
            Source::Sec | Source::SecEtf | Source::Sec13f | Source::SecNames => {
                "Add SEC_CONTACT=<your email> to .env and restart to get SEC reports"
            }
            Source::Tiingo => {
                "Add TIINGO_KEY=<your key> to .env and restart to find stocks and prices"
            }
            Source::Fred => "Add FRED_KEY=<your key> to .env and restart to get exchange rates",
        }
    }
}

/// A stock or fund, as found by a search. Also an investment firm: then the ID
/// is its number at the SEC, and the kind says how the search found it.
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
    /// Whether it is a company's stock, which has reports. Funds have none.
    pub fn is_equity(&self) -> bool {
        self.kind.eq_ignore_ascii_case("equity")
    }
}

/// What one download brings: several reports, each with its kind.
pub type NewReports = Vec<(ReportKind, Report)>;

/// What the app asks a download thread to do.
#[derive(Debug, PartialEq)]
pub enum Request {
    /// For symbols at Tiingo, and for firms at the SEC. `id` lets the UI ignore answers to searches it
    /// has since replaced.
    Search { id: u64, text: String },
    /// Everything the source has on a symbol.
    Reports { symbol: String },
}

/// What a download thread answers. `Result` is either `Ok` with the data or
/// `Err` with the reason why there is none.
pub enum Response {
    Search {
        source: Source,
        id: u64,
        result: Result<Vec<Symbol>, Failure>,
    },
    Reports {
        source: Source,
        symbol: String,
        result: Result<NewReports, Failure>,
    },
}

/// Why a download failed.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    /// Ready to display, so without any API key.
    pub message: String,
    /// Whether a request limit is reached, so that more requests are pointless.
    pub limited: bool,
}

impl Request {
    /// The answer to give when a request is not worth sending any more.
    pub fn fail(self, source: Source, failure: Failure) -> Response {
        match self {
            Request::Search { id, .. } => Response::Search {
                source,
                id,
                result: Err(failure),
            },
            Request::Reports { symbol } => Response::Reports {
                source,
                symbol,
                result: Err(failure),
            },
        }
    }
}

impl Response {
    /// Who answered.
    pub fn source(&self) -> Source {
        match self {
            Response::Search { source, .. } | Response::Reports { source, .. } => *source,
        }
    }

    /// What went wrong, if anything did.
    pub fn failure(&self) -> Option<&Failure> {
        match self {
            Response::Search { result, .. } => result.as_ref().err(),
            Response::Reports { result, .. } => result.as_ref().err(),
        }
    }
}

/// For sources without a search.
/// `fetch` is a closure: a function given as a value, which each source makes
/// with its own key in it.
fn handle_reports(
    source: Source,
    request: Request,
    fetch: impl Fn(&str) -> Result<NewReports, Failure>,
) -> Response {
    match request {
        Request::Reports { symbol } => Response::Reports {
            source,
            result: fetch(&symbol),
            symbol,
        },
        search => {
            let message = format!("{} has no symbol search", source.name());
            let limited = false;
            search.fail(source, Failure { message, limited })
        }
    }
}

/// Runs `handle` for each request, starting them at least `gap` apart.
/// Returns the two channel ends that the app keeps: one to send requests, one
/// to receive answers. The thread ends when the app drops the first.
///
/// `Q` and `R` stand for any types of request and answer. `Send` means that a
/// type may move to another thread, and `'static` that it borrows nothing that
/// could be gone by then.
pub fn spawn_worker<Q: Send + 'static, R: Send + 'static>(
    gap: Duration,
    handle: impl Fn(Q) -> R + Send + 'static,
) -> (Sender<Q>, Receiver<R>) {
    let (request_tx, request_rx) = channel();
    let (response_tx, response_rx) = channel();
    thread::spawn(move || {
        let mut last: Option<Instant> = None;
        for request in request_rx {
            if let Some(last) = last {
                thread::sleep(gap.saturating_sub(last.elapsed()));
            }
            last = Some(Instant::now());
            if response_tx.send(handle(request)).is_err() {
                break;
            }
        }
    });
    (request_tx, response_rx)
}

/// Gets web pages from one provider, adding its API key to every request.
///
/// ureq is a simple HTTP client. It waits for each answer, which is fine here
/// because it runs on a download thread.
struct Http {
    agent: ureq::Agent,
    /// Name of the URL parameter that carries the key.
    key_param: &'static str,
    api_key: String,
}

impl Http {
    /// Prepares a client that gives up after 20 seconds. Error codes such as
    /// 404 do not become Rust errors, as the providers explain them in the
    /// body.
    fn new(key_param: &'static str, api_key: String) -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .build();
        Self {
            agent: config.into(),
            key_param,
            api_key,
        }
    }

    /// Returns the HTTP status and body.
    /// The `mut` in `let mut request` is needed because each step replaces it.
    fn get(&self, url: &str, params: &[(&str, &str)]) -> Result<(u16, String)> {
        let mut request = self.agent.get(url);
        for (name, value) in params {
            request = request.query(name, value);
        }
        request = request.query(self.key_param, &self.api_key);
        let mut response = request.call()?;
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_BODY_BYTES)
            .read_to_string()?;
        Ok((response.status().as_u16(), body))
    }

    /// Display-ready error text that never contains the API key.
    fn describe(&self, error: &anyhow::Error) -> String {
        redact(&format!("{error:#}"), &self.api_key)
    }
}

/// Request URLs carry the API key, so drop URLs and any copy of the key.
/// Also collapses whitespace, since errors are shown on one line.
fn redact(message: &str, api_key: &str) -> String {
    message
        .split_whitespace()
        .map(|word| {
            if word.contains("://") {
                "<url>".to_string()
            } else {
                word.replace(api_key, "<key>")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An error may hold the whole URL, so neither it nor the key may get
    /// through.
    #[test]
    fn errors_never_show_the_key() {
        let text = redact(
            "GET https://x.org/a?api_key=abc123&b=1 failed:\n key abc123 bad",
            "abc123",
        );
        assert_eq!(text, "GET <url> failed: key <key> bad");
    }

    /// Two requests at once are still handled one after the other, with the gap
    /// between.
    #[test]
    fn requests_are_spaced_out() {
        let gap = Duration::from_millis(60);
        let (tx, rx) = spawn_worker(gap, |(): ()| Instant::now());
        tx.send(()).unwrap();
        tx.send(()).unwrap();
        let (first, second) = (rx.recv().unwrap(), rx.recv().unwrap());
        // Allow a little for the time between taking the request and handling it.
        assert!(second - first >= gap - Duration::from_millis(10));
    }
}
