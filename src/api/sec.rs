//! The SEC: financial statements of companies, portfolios of funds, and the
//! holdings of investment firms. Python scripts get them, because their library
//! EdgarTools knows how to read the filings.

use std::{
    cell::OnceCell,
    io::Read,
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

// anyhow: errors with a message. serde: reads the script's JSON answer.
use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;

use super::{Failure, NewReports, Request, Response, Source, Symbol, handle_reports};
use crate::{
    pattern::Pattern,
    report::{Report, ReportKind, Table},
};

/// The Python that `python/setup.sh` installs, only for this app.
const PYTHON: &str = "python/.env/venv/bin/python";
/// The folder with the scripts, one for each kind of filing.
const SCRIPTS: &str = "python";
/// Where EdgarTools keeps what it downloaded, to ask the SEC only for news.
const DATA_DIR: &str = "python/.env/data";
/// How long to wait before giving up on a script. A fund's largest files can take
/// half a minute.
const TIMEOUT: Duration = Duration::from_secs(90);
/// How long to wait between scripts, so that the requests of one do not add to
/// those of the next.
const GAP: Duration = Duration::from_secs(1);
/// The most requests that a script may send in a second. The SEC allows ten.
/// Half of that leaves room for a second window of the app, as each has its own
/// count.
const PER_SECOND: &str = "5";

/// What the scripts print: `{"error": ...}`, or the name of what was asked for
/// and its contents.
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Answer {
    Reports(Statements),
    Etf(Etf),
    Firm(Firm),
    Found(Vec<FoundFirm>),
    /// Tickers, names and kinds.
    Names(Table),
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

/// What there is on a fund.
#[derive(Deserialize)]
struct Etf {
    facts: Table,
    breakdown: Table,
    holdings: Table,
}

/// What there is on an investment firm.
#[derive(Deserialize)]
struct Firm {
    facts: Table,
    holdings: Table,
}

/// One result of a search for firms.
#[derive(Deserialize)]
struct FoundFirm {
    cik: String,
    name: String,
    place: String,
    /// Whether it was found by what it holds, and not by its name.
    holds: bool,
}

/// What comes before a firm's number to make it a "symbol". No ticker looks
/// like that, so both can have folders side by side.
const FIRM: &str = "CIK";

/// The two ends that the app keeps of a thread: for requests and for answers.
type Worker = (Sender<Request>, Receiver<Response>);

/// The most results of a search by name. More would be too many to look through.
pub const NAMES_LIMIT: usize = 500;

/// Starts the threads for company reports, funds, firms and names, in this
/// order.
/// `contact` is the email address that the SEC asks automated tools to give.
///
/// Each has its own queue, so that one kind of request need not wait behind all
/// of another. But only one may ask the SEC at a time, to stay within its
/// limits. A `Mutex` sees to that: a thread must lock it first, and waits while
/// another has it. `Arc` lets all threads own the same one.
pub fn spawn(contact: String) -> [Worker; 4] {
    let last_run = Arc::new(Mutex::new(None));
    [
        Source::Sec,
        Source::SecEtf,
        Source::Sec13f,
        Source::SecNames,
    ]
    .map(|source| {
        let (contact, last_run) = (contact.clone(), Arc::clone(&last_run));
        // `OnceCell` is empty until it is set, and then stays as it is.
        let names: OnceCell<Vec<Symbol>> = OnceCell::new();
        super::spawn_worker(Duration::ZERO, move |request| {
            // Once the names are here, searching them needs no script.
            if let (Some(names), Request::Search { id, text }) = (names.get(), &request) {
                let (id, result) = (*id, Ok(search_names(names, text)));
                return Response::Search { source, id, result };
            }
            // A lock is "poisoned" if a thread failed while it had it. The time
            // in this one is fine even then.
            let mut last_run = last_run.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(end) = *last_run {
                thread::sleep(GAP.saturating_sub(Instant::now() - end));
            }
            let response = handle(source, request, &contact, &names);
            *last_run = Some(Instant::now());
            response // the lock opens when `last_run` goes out of scope
        })
    })
}

/// Does what one request asks for.
fn handle(
    source: Source,
    request: Request,
    contact: &str,
    names: &OnceCell<Vec<Symbol>>,
) -> Response {
    let failure = |error: anyhow::Error| Failure {
        message: super::redact(&format!("{error:#}"), contact),
        limited: false,
    };
    match request {
        Request::Search { id, text } if source == Source::Sec13f => Response::Search {
            source,
            id,
            result: search(contact, &text).map_err(failure),
        },
        Request::Search { id, text } if source == Source::SecNames => Response::Search {
            source,
            id,
            result: all_names(contact)
                .map(|all| search_names(names.get_or_init(|| all), &text))
                .map_err(failure),
        },
        request => handle_reports(source, request, |symbol| {
            fetch(source, contact, symbol).map_err(failure)
        }),
    }
}

/// Finds investment firms by name, and by what they hold.
fn search(contact: &str, text: &str) -> Result<Vec<Symbol>> {
    let Answer::Found(firms) = ask("sec_13f.py", &["search", text], contact)? else {
        bail!("the SEC script gave another answer than asked for");
    };
    let firms = firms.into_iter().map(|firm| Symbol {
        id: format!("{FIRM}{}", firm.cik),
        name: firm.name,
        kind: if firm.holds { "Holder" } else { "Name" }.into(),
        region: firm.place,
        currency: "USD".into(),
    });
    Ok(firms.collect())
}

/// Gets the names of all US funds and companies.
fn all_names(contact: &str) -> Result<Vec<Symbol>> {
    let Answer::Names(table) = ask("sec_names.py", &[], contact)? else {
        bail!("the SEC script gave another answer than asked for");
    };
    let symbols = table.rows.into_iter().map(|row| {
        // This also checks that a row has three values.
        let Ok([id, name, kind]) = <[String; 3]>::try_from(row) else {
            bail!("the SEC script gave an incomplete answer");
        };
        Ok(Symbol {
            id,
            name,
            kind,
            region: "United States".into(),
            currency: "USD".into(),
        })
    });
    symbols.collect()
}

/// Finds a pattern in names and tickers. ETFs come first, then companies, then
/// mutual funds, as those are listed once for each of many share classes.
fn search_names(names: &[Symbol], text: &str) -> Vec<Symbol> {
    let pattern = Pattern::new(text);
    let matches = |s: &&Symbol| pattern.matches(&s.name) || pattern.matches(&s.id);
    let mut found: Vec<&Symbol> = names.iter().filter(matches).collect();
    found.sort_by_key(|s| {
        let group = match s.kind.as_str() {
            "ETF" => 0,
            "Equity" => 1,
            _ => 2,
        };
        (group, s.name.to_lowercase())
    });
    found.into_iter().take(NAMES_LIMIT).cloned().collect()
}

/// Gets everything on one company, fund or firm.
fn fetch(source: Source, contact: &str, symbol: &str) -> Result<NewReports> {
    let answer = match source {
        Source::SecEtf => ask("sec_etf.py", &[symbol], contact),
        Source::Sec13f => {
            let number = symbol.trim_start_matches(FIRM);
            ask("sec_13f.py", &["holdings", number], contact)
        }
        _ => ask("sec_reports.py", &[symbol], contact),
    }?;
    reports(answer)
}

/// Runs a script and reads its answer.
fn ask(script: &str, arguments: &[&str], contact: &str) -> Result<Answer> {
    if !Path::new(PYTHON).exists() {
        bail!("Python is not set up; run cargo build and look at its warnings");
    }
    std::fs::create_dir_all(DATA_DIR)?;
    parse(&run(command(script, arguments, contact)?, TIMEOUT)?)
}

/// The command that runs a script. EdgarTools takes the email address, the speed
/// limit and its folder from the environment.
fn command(script: &str, arguments: &[&str], contact: &str) -> Result<Command> {
    let mut command = Command::new(PYTHON);
    command
        .arg(Path::new(SCRIPTS).join(script))
        .args(arguments)
        .env("EDGAR_IDENTITY", contact)
        .env("EDGAR_RATE_LIMIT_PER_SEC", PER_SECOND)
        .env("EDGAR_LOCAL_DATA_DIR", std::path::absolute(DATA_DIR)?);
    Ok(command)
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

/// Reads a script's answer. What it calls an error becomes a Rust error.
fn parse(output: &str) -> Result<Answer> {
    match serde_json::from_str(output).context("the SEC script failed")? {
        Answer::Error(message) => bail!(message),
        answer => Ok(answer),
    }
}

/// Turns an answer into reports, and checks that every table is complete.
fn reports(answer: Answer) -> Result<NewReports> {
    let reports = match answer {
        Answer::Reports(statements) => vec![
            (ReportKind::IncomeStatement, statements.income_statement),
            (ReportKind::BalanceSheet, statements.balance_sheet),
            (ReportKind::CashFlow, statements.cash_flow),
            (ReportKind::Eps, statements.eps),
            (ReportKind::Shares, statements.shares),
        ],
        Answer::Etf(etf) => vec![
            (ReportKind::EtfFacts, vec![etf.facts]),
            (ReportKind::EtfBreakdown, vec![etf.breakdown]),
            (ReportKind::EtfHoldings, vec![etf.holdings]),
        ],
        Answer::Firm(firm) => vec![
            (ReportKind::FirmFacts, vec![firm.facts]),
            (ReportKind::FirmHoldings, vec![firm.holdings]),
        ],
        Answer::Found(_) | Answer::Names(_) | Answer::Error(_) => {
            bail!("the SEC script gave another answer than asked for")
        }
    };
    reports
        .into_iter()
        .map(|(kind, tables)| {
            let complete = |t: &Table| t.rows.iter().all(|row| row.len() == t.columns.len());
            if tables.len() != kind.files().len() || !tables.iter().all(complete) {
                bail!("the SEC script gave an incomplete answer");
            }
            Ok((kind, Report { tables }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// EdgarTools would send up to nine requests a second without the setting,
    /// so two windows of the app could pass the SEC's limit of ten.
    #[test]
    fn scripts_stay_within_the_limit() {
        let command = command("sec_etf.py", &["BND"], "contact").unwrap();
        let limit = command
            .get_envs()
            .find(|(name, _)| *name == "EDGAR_RATE_LIMIT_PER_SEC")
            .and_then(|(_, value)| value?.to_str()?.parse::<u32>().ok());
        assert!(limit.is_some_and(|limit| limit * 2 <= 10), "{limit:?}");
    }

    /// ETFs come first, and patterns may be in the ticker too.
    #[test]
    fn names_are_searched_by_pattern() {
        let name = |id: &str, name: &str, kind: &str| Symbol {
            id: id.into(),
            name: name.into(),
            kind: kind.into(),
            region: String::new(),
            currency: String::new(),
        };
        let names = [
            name("VBTLX", "Vanguard Total Bond Market Admiral", "Mutual Fund"),
            name("AVD", "American Vanguard Bondage Co", "Equity"),
            name("BND", "Vanguard Total Bond Market ETF Shares", "ETF"),
            name("AGG", "iShares Core US Aggregate Bond ETF", "ETF"),
        ];
        let found = |text| {
            let found = search_names(&names, text);
            found.into_iter().map(|s| s.id).collect::<Vec<_>>()
        };
        assert_eq!(found("vanguard*bond"), ["BND", "AVD", "VBTLX"]);
        assert_eq!(found("bond vanguard total"), ["BND", "VBTLX"]);
        assert_eq!(found("v*lx"), ["VBTLX"]);
    }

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
        let answer = parse(&format!(r#"{{"reports": {{{}}}}}"#, fields.join(","))).unwrap();
        let reports = reports(answer).unwrap();
        assert_eq!(reports.len(), 5);
        assert_eq!(reports[3].0, ReportKind::Eps);
        assert_eq!(reports[3].1.tables[1].rows[0][1], "1");

        let answer = parse(&format!(
            r#"{{"firm": {{"facts": {table}, "holdings": {table}}}}}"#
        ));
        let kinds: Vec<_> = super::reports(answer.unwrap()).unwrap();
        assert_eq!(kinds[1].0, ReportKind::FirmHoldings);
        let short = r#"{"columns": ["a", "b"], "rows": [["1"]]}"#;
        let answer = parse(&format!(
            r#"{{"firm": {{"facts": {table}, "holdings": {short}}}}}"#
        ));
        assert!(super::reports(answer.unwrap()).is_err());

        let error = parse(r#"{"error": "Company not found"}"#).err().unwrap();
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
