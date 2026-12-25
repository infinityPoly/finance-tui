//! Starts the app: reads the keys, starts the download threads, and runs the
//! loop that draws the screen and passes on keys, clicks and answers.
//!
//! A good order for reading the code: this file, `app.rs` (which tab gets the
//! input), `tabs/fred.rs` (the simplest full tab), `ui/fred.rs` (how it is
//! drawn), then `api/mod.rs` (how downloads run on other threads).

// Each `mod` line makes another source file part of the program: `mod app;` is
// `app.rs`, and `mod api;` is the folder `api` with its `mod.rs`.
mod api;
mod app;
mod assumptions;
mod funds;
mod holdings;
mod lists;
mod nav;
mod pattern;
mod plot;
mod ratios;
mod report;
mod reports;
mod series;
mod splits;
mod store;
mod symbols;
mod tabs;
mod terms;
mod ui;
mod valuation;

use std::{
    io, panic,
    path::PathBuf,
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

// anyhow: one error type that any error turns into. `context` adds a message,
// and `Result<T>` is short for `Result<T, anyhow::Error>`.
use anyhow::{Context, Result};
// ratatui: draws the text interface. crossterm, which comes with it, reads keys
// and the mouse and controls the terminal.
use ratatui::{
    DefaultTerminal,
    crossterm::{
        event::{self, DisableMouseCapture, EnableMouseCapture, Event},
        execute,
    },
};

use api::{fred, sec, tiingo};
use app::{App, Setup};
use store::session;
use symbols::Senders;

/// Answers from the download threads.
/// A `Receiver` is the end of a channel that values come out of.
struct Responses {
    fred: Receiver<fred::Response>,
    stocks: Vec<Receiver<api::Response>>,
}

/// Reads a key from the environment. `None` if it is not set or blank. The `?`
/// after `ok()` returns `None` at once when there is no value.
fn key(name: &str) -> Option<String> {
    let value = std::env::var(name).ok()?.trim().to_string();
    (!value.is_empty()).then_some(value)
}

/// Sets everything up, runs the app, and puts the terminal back as it was. When
/// `main` returns an `Err`, Rust prints it and exits with an error code.
fn main() -> Result<()> {
    dotenvy::dotenv().ok(); // the keys may also come from the environment
    let fred_key = key("FRED_KEY").context(
        "FRED_KEY is not set. Put FRED_KEY=<your key> in a .env file here.\n\
         Free keys: https://fred.stlouisfed.org/docs/api/api_key.html",
    )?;

    let state_dir = store::state_dir();
    let session_path = state_dir.as_ref().map(|dir| dir.join("session.json"));
    let mut problem = None;
    let session = session_path.as_deref().and_then(|path| {
        session::load(path).unwrap_or_else(|error| {
            problem = Some(format!(
                "Could not read the saved session, starting fresh: {error:#}"
            ));
            None
        })
    });

    let (rates, rate_responses) = fred::spawn_rates(fred_key.clone());
    let (fred_requests, fred_responses) = fred::spawn(fred_key);
    let mut senders = Senders {
        fred: Some(rates),
        ..Senders::default()
    };
    let mut responses = Responses {
        fred: fred_responses,
        stocks: vec![rate_responses],
    };
    if let Some(contact) = key("SEC_CONTACT") {
        let [reports, etfs, firms, names] = sec::spawn(contact);
        senders.sec = Some(reports.0);
        senders.etfs = Some(etfs.0);
        senders.firms = Some(firms.0);
        senders.names = Some(names.0);
        responses
            .stocks
            .extend([reports.1, etfs.1, firms.1, names.1]);
    }
    if let Some(key) = key("TIINGO_KEY") {
        let (requests, answers) = tiingo::spawn(key);
        senders.tiingo = Some(requests);
        responses.stocks.push(answers);
    }
    let mut app = App::new(Setup {
        fred: fred_requests,
        stocks: senders,
        today: chrono::Local::now().date_naive(),
        session,
        reports_dir: "fundamentals".into(),
        lists_path: state_dir.map(|dir| dir.join("lists.json")),
    });
    if let Some(problem) = problem {
        app.shared.status = problem;
    }

    let mut terminal = ratatui::init();
    // ratatui restores the terminal on panic, but does not release the mouse.
    let restore = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        let _ = execute!(io::stdout(), DisableMouseCapture);
        restore(info);
    }));
    let result = execute!(io::stdout(), EnableMouseCapture)
        .map_err(Into::into)
        .and_then(|()| run(&mut terminal, &mut app, &responses, session_path));
    let _ = execute!(io::stdout(), DisableMouseCapture);
    ratatui::restore();
    result
}

/// The main loop, until the user quits. Draws only when something changed, and
/// saves the session whenever it differs from what was last saved.
///
/// `&mut App` lends the app to this function: it may change it, but `main`
/// still owns it.
fn run(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    responses: &Responses,
    session_path: Option<PathBuf>,
) -> Result<()> {
    let mut saved = app.session();
    let mut redraw = true;
    while !app.quit {
        app.shared.today = chrono::Local::now().date_naive(); // it may be past midnight
        redraw |= app.tick(Instant::now());
        if redraw {
            terminal.draw(|frame| ui::draw(frame, app))?;
            redraw = false;
        }

        // Handle everything that is waiting before drawing again, so fast
        // mouse movement cannot build up a backlog.
        let mut wait: Duration = Duration::from_millis(50);
        while !app.quit && event::poll(wait)? {
            match event::read()? {
                Event::Key(key) => app.on_key(key),
                Event::Mouse(mouse) => app.on_mouse(mouse),
                _ => {}
            }
            redraw = true;
            wait = Duration::ZERO;
        }
        for response in responses.fred.try_iter() {
            app.on_fred(response);
            redraw = true;
        }
        for response in responses.stocks.iter().flat_map(|r| r.try_iter()) {
            app.on_stock_data(response);
            redraw = true;
        }

        if let Some(path) = &session_path {
            let current = app.session();
            if current != saved {
                if let Err(error) = session::save(path, &current) {
                    app.shared.status = format!("Could not save the session: {error:#}");
                }
                saved = current;
            }
        }
    }
    Ok(())
}
