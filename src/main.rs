mod api;
mod app;
mod lists;
mod nav;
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

use std::{
    io, panic,
    path::PathBuf,
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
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
struct Responses {
    fred: Receiver<fred::Response>,
    stocks: Vec<Receiver<api::Response>>,
}

fn key(name: &str) -> Option<String> {
    let value = std::env::var(name).ok()?.trim().to_string();
    (!value.is_empty()).then_some(value)
}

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
    let (sec, sec_responses) = key("SEC_CONTACT").map(sec::spawn).unzip();
    let (tiingo, tiingo_responses) = key("TIINGO_KEY").map(tiingo::spawn).unzip();
    let stock_responses = [sec_responses, tiingo_responses, Some(rate_responses)];
    let responses = Responses {
        fred: fred_responses,
        stocks: stock_responses.into_iter().flatten().collect(),
    };
    let mut app = App::new(Setup {
        fred: fred_requests,
        stocks: Senders {
            sec,
            tiingo,
            fred: Some(rates),
        },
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
        let mut wait = Duration::from_millis(50);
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
