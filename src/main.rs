mod api;
mod app;
mod nav;
mod plot;
mod report;
mod series;
mod store;
mod symbols;
mod tabs;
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

use api::{alpha_vantage, fred};
use app::{App, Setup};
use store::{session, usage::Usage};

/// Answers from the download threads.
struct Responses {
    fred: Receiver<fred::Response>,
    alpha_vantage: Option<Receiver<alpha_vantage::Response>>,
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

    let (fred_requests, fred_responses) = fred::spawn(fred_key);
    let (av_requests, av_responses) = key("ALPHAVANTAGE_KEY").map(alpha_vantage::spawn).unzip();
    let responses = Responses {
        fred: fred_responses,
        alpha_vantage: av_responses,
    };
    let mut app = App::new(Setup {
        fred: fred_requests,
        alpha_vantage: av_requests,
        today: chrono::Local::now().date_naive(),
        session,
        usage: Usage::load(state_dir.map(|dir| dir.join("alpha_vantage_usage.json"))),
        reports_dir: "fundamentals".into(),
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
        for response in responses.alpha_vantage.iter().flat_map(|r| r.try_iter()) {
            app.on_alpha_vantage(response);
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
