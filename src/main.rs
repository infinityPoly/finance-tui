mod app;
mod fred;
mod series;
mod storage;
mod ui;

use std::{io, panic, path::PathBuf, sync::mpsc::Receiver, time::{Duration, Instant}};

use anyhow::{Result, bail};
use ratatui::{
    DefaultTerminal,
    crossterm::{
        event::{self, DisableMouseCapture, EnableMouseCapture, Event},
        execute,
    },
};

use app::App;
use fred::Response;

fn main() -> Result<()> {
    dotenvy::dotenv().ok(); // the key may also come from the environment
    let api_key = std::env::var("FRED_KEY").unwrap_or_default().trim().to_string();
    if api_key.is_empty() {
        bail!(
            "FRED_KEY is not set. Put FRED_KEY=<your key> in a .env file here.\n\
             Free keys: https://fred.stlouisfed.org/docs/api/api_key.html"
        );
    }

    let session_path = storage::session_path();
    let mut problem = None;
    let session = session_path.as_deref().and_then(|path| {
        storage::load_session(path).unwrap_or_else(|error| {
            problem = Some(format!("Could not read the saved session, starting fresh: {error:#}"));
            None
        })
    });

    let (requests, responses) = fred::spawn_worker(api_key);
    let mut app = App::new(requests, chrono::Local::now().date_naive(), session);
    if let Some(problem) = problem {
        app.status = problem;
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
    responses: &Receiver<Response>,
    session_path: Option<PathBuf>,
) -> Result<()> {
    let mut saved = app.session();
    let mut redraw = true;
    while !app.quit {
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
        for response in responses.try_iter() {
            app.on_response(response);
            redraw = true;
        }

        if let Some(path) = &session_path {
            let session = app.session();
            if session != saved {
                if let Err(error) = storage::save_session(path, &session) {
                    app.status = format!("Could not save the session: {error:#}");
                }
                saved = session;
            }
        }
    }
    Ok(())
}
