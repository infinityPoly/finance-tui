//! Talking to the data providers. Requests run on worker threads, one per
//! provider, so that neither the UI nor the other provider has to wait.

pub mod alpha_vantage;
pub mod fred;

use std::{
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::{Duration, Instant},
};

use anyhow::Result;

const MAX_BODY_BYTES: u64 = 20 * 1024 * 1024;

/// Runs `handle` for each request, starting them at least `gap` apart.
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

struct Http {
    agent: ureq::Agent,
    /// Name of the URL parameter that carries the key.
    key_param: &'static str,
    api_key: String,
}

impl Http {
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
    fn get(&self, url: &str, params: &[(&str, &str)]) -> Result<(u16, String)> {
        let mut request = self.agent.get(url).query(self.key_param, &self.api_key);
        for (name, value) in params {
            request = request.query(name, value);
        }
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

    #[test]
    fn errors_never_show_the_key() {
        let text = redact(
            "GET https://x.org/a?api_key=abc123&b=1 failed:\n key abc123 bad",
            "abc123",
        );
        assert_eq!(text, "GET <url> failed: key <key> bad");
    }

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
