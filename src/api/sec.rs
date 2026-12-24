//! The SEC: financial statements as companies file them. A Python script gets
//! them, because its EdgarTools library knows how to read them.

use std::{
    io::Read,
    path::Path,
    process::{Command, Stdio},
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::Duration,
};

// anyhow: errors with a message. serde: reads the script's JSON answer.
use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;

use super::{Failure, NewReports, Request, Response, Source, handle_reports};
use crate::report::{Report, ReportKind, Table};

/// The Python that `python/setup.sh` installs, only for this app.
const PYTHON: &str = "python/.env/venv/bin/python";
/// The script that gets the reports of one company.
const SCRIPT: &str = "python/sec_reports.py";
/// Where EdgarTools keeps what it downloaded, to ask the SEC only for news.
const DATA_DIR: &str = "python/.env/data";
/// How long to wait before giving up on the script.
const TIMEOUT: Duration = Duration::from_secs(60);
/// Each company takes two or three requests, and the SEC allows ten a second.
const GAP: Duration = Duration::from_secs(1);

/// What the script prints: either `{"reports": ...}` or `{"error": ...}`.
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Answer {
    Reports(Statements),
    Error(String),
}

/// Each has an annual and a quarterly table.
/// The fields have the names that the script uses.
#[derive(Deserialize)]
struct Statements {
    income_statement: Vec<Table>,
    balance_sheet: Vec<Table>,
    cash_flow: Vec<Table>,
    eps: Vec<Table>,
    shares: Vec<Table>,
}

/// `contact` is the email address that the SEC asks automated tools to give.
/// Starts the thread that gets SEC reports.
pub fn spawn(contact: String) -> (Sender<Request>, Receiver<Response>) {
    super::spawn_worker(GAP, move |request| {
        handle_reports(Source::Sec, request, |symbol| {
            fetch(&contact, symbol).map_err(|error| Failure {
                message: super::redact(&format!("{error:#}"), &contact),
                limited: false,
            })
        })
    })
}

/// Runs the script for one symbol. The email address goes into the script's
/// environment, from where EdgarTools takes it.
fn fetch(contact: &str, symbol: &str) -> Result<NewReports> {
    if !Path::new(PYTHON).exists() {
        bail!("Python is not set up; run cargo build and look at its warnings");
    }
    std::fs::create_dir_all(DATA_DIR)?;
    let mut command = Command::new(PYTHON);
    command
        .args([SCRIPT, symbol])
        .env("EDGAR_IDENTITY", contact)
        .env("EDGAR_LOCAL_DATA_DIR", std::path::absolute(DATA_DIR)?);
    parse(&run(command, TIMEOUT)?)
}

/// Runs a program and returns its output, without touching the terminal.
/// A second thread reads the output, so that this one can stop waiting after
/// `timeout` and end the program.
fn run(mut command: Command, timeout: Duration) -> Result<String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("could not start Python")?;
    let mut stdout = child.stdout.take().context("no output")?;
    let (sender, receiver) = channel();
    thread::spawn(move || {
        let mut text = String::new();
        let result = stdout.read_to_string(&mut text).map(|_| text);
        let _ = sender.send(result);
    });
    let output = receiver.recv_timeout(timeout);
    if output.is_err() {
        let _ = child.kill();
    }
    child.wait()?;
    Ok(output.map_err(|_| anyhow!("reading SEC reports took too long"))??)
}

/// Reads the script's answer, and checks that every table is complete.
fn parse(output: &str) -> Result<NewReports> {
    let answer = serde_json::from_str(output).context("the SEC script failed")?;
    let statements = match answer {
        Answer::Reports(statements) => statements,
        Answer::Error(message) => bail!(message),
    };
    let reports = [
        (ReportKind::IncomeStatement, statements.income_statement),
        (ReportKind::BalanceSheet, statements.balance_sheet),
        (ReportKind::CashFlow, statements.cash_flow),
        (ReportKind::Eps, statements.eps),
        (ReportKind::Shares, statements.shares),
    ];
    reports
        .into_iter()
        .map(|(kind, tables)| {
            let complete = |t: &Table| t.rows.iter().all(|row| row.len() == t.columns.len());
            if tables.len() != 2 || !tables.iter().all(complete) {
                bail!("the SEC script gave an incomplete answer");
            }
            Ok((kind, Report { tables }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A full answer, an error from the script, and no answer at all.
    #[test]
    fn answers_of_the_script() {
        let table = r#"{"columns": ["fiscalDateEnding", "x"], "rows": [["2025-12-31", "1"]]}"#;
        let names = [
            "income_statement",
            "balance_sheet",
            "cash_flow",
            "eps",
            "shares",
        ];
        let fields = names.map(|name| format!(r#""{name}": [{table}, {table}]"#));
        let reports = parse(&format!(r#"{{"reports": {{{}}}}}"#, fields.join(","))).unwrap();
        assert_eq!(reports.len(), 5);
        assert_eq!(reports[3].0, ReportKind::Eps);
        assert_eq!(reports[3].1.tables[1].rows[0][1], "1");

        let error = parse(r#"{"error": "Company not found"}"#).unwrap_err();
        assert_eq!(error.to_string(), "Company not found");
        assert!(parse("").is_err());
    }

    /// A program that takes too long is ended instead of waited for.
    #[test]
    fn programs_that_hang_are_stopped() {
        let mut echo = Command::new("echo");
        echo.arg("hello");
        assert_eq!(run(echo, Duration::from_secs(5)).unwrap(), "hello\n");
        let mut sleep = Command::new("sleep");
        sleep.arg("30");
        assert!(run(sleep, Duration::from_millis(50)).is_err());
    }
}
