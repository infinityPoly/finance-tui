//! Tests of whole tabs: keys, clicks and what ends up on screen.

use std::{
    path::Path,
    sync::mpsc::{Receiver, channel},
};

// ratatui: `TestBackend` is a terminal in memory, so tests can read the screen.
use ratatui::{Terminal, backend::TestBackend, style::Color};

use super::*;
use crate::{
    api::{
        self, Failure, NewReports, Source, Symbol,
        fred::{Request, Response, SeriesMeta},
    },
    plot::{Data, View},
    report::{Period, Report, ReportKind, Table},
    series::{Point, Range},
    store::{reports::tests::age_file, tests::TempDir},
    ui::{self, chart::GUTTER},
};

/// An app without a network. The tests take its requests from the channels, and
/// answer them in place of the download threads.
struct Test {
    app: App,
    fred: Receiver<Request>,
    sec: Receiver<api::Request>,
    tiingo: Receiver<api::Request>,
    rates: Receiver<api::Request>,
    etfs: Receiver<api::Request>,
    firms: Receiver<api::Request>,
    names: Receiver<api::Request>,
}

/// Starts an app, as after a restart if there is a session.
fn setup(session: Option<Session>, reports_dir: &Path) -> Test {
    let (fred_tx, fred) = channel();
    let (sec_tx, sec) = channel();
    let (tiingo_tx, tiingo) = channel();
    let (rates_tx, rates) = channel();
    let (etfs_tx, etfs) = channel();
    let (firms_tx, firms) = channel();
    let (names_tx, names) = channel();
    let app = App::new(Setup {
        fred: fred_tx,
        stocks: Senders {
            sec: Some(sec_tx),
            tiingo: Some(tiingo_tx),
            fred: Some(rates_tx),
            etfs: Some(etfs_tx),
            firms: Some(firms_tx),
            names: Some(names_tx),
        },
        today: chrono::Local::now().date_naive(),
        session,
        reports_dir: reports_dir.into(),
        lists_path: Some(reports_dir.join("lists.json")),
    });
    Test {
        app,
        fred,
        sec,
        tiingo,
        rates,
        etfs,
        firms,
        names,
    }
}

/// A made-up FRED series.
fn meta(id: &str, units: &str) -> SeriesMeta {
    SeriesMeta {
        id: id.into(),
        title: format!("{id} title"),
        units: units.into(),
        units_short: units.into(),
        frequency_short: "M".into(),
    }
}

/// Turns values into points, one a year from 2020 on.
fn yearly(values: &[f64]) -> Vec<Point> {
    let dates = (2020..).map(|year| NaiveDate::from_ymd_opt(year, 1, 1).unwrap());
    dates
        .zip(values)
        .map(|(date, &value)| Point { date, value })
        .collect()
}

/// An app on the FRED tab with loaded yearly series: (id, units, values).
fn fred_with(series: &[(&str, &str, &[f64])]) -> Test {
    let mut t = setup(None, Path::new("unused"));
    t.app.open_tab(Tab::Fred);
    t.app.shared.today = "2024-06-01".parse().unwrap();
    for (id, units, values) in series {
        t.app.fred.add(meta(id, units), true, &mut t.app.shared);
        t.app.on_fred(Response::Load {
            series_id: id.to_string(),
            result: Ok(yearly(values)),
        });
    }
    t
}

/// A made-up stock or fund.
fn symbol(id: &str, kind: &str) -> Symbol {
    Symbol {
        id: id.into(),
        name: format!("{id} Company"),
        kind: kind.into(),
        region: "United States".into(),
        currency: "USD".into(),
    }
}

/// An app on the given tab after opening IBM and QQQ from a search.
fn symbols_open(tab: Tab, dir: &Path) -> Test {
    let mut t = setup(None, dir);
    t.app.open_tab(tab);
    type_text(&mut t.app, "i");
    press(&mut t.app, KeyCode::Enter);
    let api::Request::Search { id, .. } = t.tiingo.try_recv().unwrap() else {
        panic!()
    };
    let found = vec![symbol("QQQ", "ETF"), symbol("IBM", "Equity")];
    t.app.on_stock_data(api::Response::Search {
        source: Source::Tiingo,
        id,
        result: Ok(found),
    });
    press(&mut t.app, KeyCode::Enter); // QQQ
    press(&mut t.app, KeyCode::BackTab);
    press(&mut t.app, KeyCode::Down);
    press(&mut t.app, KeyCode::Enter); // IBM
    t
}

/// Makes a report from lines of values with commas between them. Its annual and
/// quarterly tables are the same.
fn sheet(columns: &str, rows: &[&str]) -> Report {
    let split = |line: &str| line.split(',').map(String::from).collect::<Vec<_>>();
    let table = Table {
        columns: split(columns),
        rows: rows.iter().map(|r| split(r)).collect(),
    };
    Report {
        tables: vec![table.clone(), table],
    }
}

/// What the sources say about a made-up company, which split 2:1 in 2026.
fn company(symbol: &str, source: Source) -> Result<NewReports, Failure> {
    let rows = if symbol == "IBM" {
        ["2025-12-31,67000000000,100", "2024-12-31,62000000000,50"]
    } else {
        ["2025-12-31,90,100", "2024-12-31,60,50"]
    };
    let report = |kind| match kind {
        ReportKind::IncomeStatement => {
            let mut report = sheet("fiscalDateEnding,totalRevenue,netIncome", &rows);
            report.tables[1].rows[0][1] = "17000000000".into();
            report
        }
        ReportKind::Eps => sheet(
            "fiscalDateEnding,filed,epsDiluted",
            &["2025-12-31,2026-01-30,4"],
        ),
        ReportKind::Splits => sheet("effective_date,split_factor", &["2026-02-10,2"]),
        ReportKind::Prices => sheet(
            "date,close",
            &["2026-02-10,42", "2026-02-09,80", "2025-12-31,80"],
        ),
        ReportKind::Dividends => sheet("ex_dividend_date,amount", &["2025-06-01,3"]),
        _ => sheet("fiscalDateEnding,unused", &["2025-12-31,1"]),
    };
    let kinds = source.reports().iter();
    Ok(kinds.map(|&kind| (kind, report(kind))).collect())
}

/// A failed download. `limited` tells that a request limit was reached.
fn failure(message: &str, limited: bool) -> Result<NewReports, Failure> {
    let message = message.into();
    Err(Failure { message, limited })
}

/// Answers requests for reports until there are none, and returns what they
/// were.
fn answer_all(
    t: &mut Test,
    answer: impl Fn(&str, Source) -> Result<NewReports, Failure>,
) -> Vec<(String, Source)> {
    let mut asked = Vec::new();
    loop {
        let before = asked.len();
        for source in Source::ALL {
            let requests = match source {
                Source::Sec => &t.sec,
                Source::Tiingo => &t.tiingo,
                Source::Fred => &t.rates,
                Source::SecEtf => &t.etfs,
                Source::Sec13f => &t.firms,
                Source::SecNames => &t.names,
            };
            let Ok(request) = requests.try_recv() else {
                continue;
            };
            assert!(requests.try_recv().is_err(), "only one request at a time");
            let api::Request::Reports { symbol } = request else {
                panic!()
            };
            asked.push((symbol.clone(), source));
            t.app.on_stock_data(api::Response::Reports {
                source,
                result: answer(&symbol, source),
                symbol,
            });
        }
        if asked.len() == before {
            return asked;
        }
    }
}

/// What `answer_all` returns if IBM was asked for at these sources.
fn ibm(sources: &[Source]) -> Vec<(String, Source)> {
    sources.iter().map(|s| ("IBM".into(), *s)).collect()
}

/// Puts what a source has on IBM in files.
fn save_ibm(dir: &Path, source: Source) {
    for (kind, report) in company("IBM", source).unwrap() {
        ReportStore::new(dir.into())
            .save("IBM", kind, &report)
            .unwrap();
    }
}

/// Makes the files of a source older.
fn age_ibm(dir: &Path, source: Source, days: u64) {
    for file in source.reports().iter().flat_map(|kind| kind.files()) {
        age_file(&dir.join("IBM").join(file), days);
    }
}

/// Presses one key.
fn press(app: &mut App, code: KeyCode) {
    app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
}

/// Presses a key for each character.
fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, KeyCode::Char(c));
    }
}

/// Draws the app in a terminal of this size, and returns the screen as text.
fn render(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| ui::draw(frame, app)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                + "\n"
        })
        .collect()
}

/// How many characters of the plot have each of these colours.
fn count_colors(app: &mut App, colors: [Color; 4]) -> [usize; 4] {
    let mut terminal = Terminal::new(TestBackend::new(140, 50)).unwrap();
    terminal.draw(|frame| ui::draw(frame, app)).unwrap();
    let buffer = terminal.backend().buffer();
    let plot = app.shared.hits.plot;
    colors.map(|color| {
        plot.positions()
            .filter(|pos| buffer[*pos].fg == color)
            .count()
    })
}

/// Points the mouse at the first row of the tab's list that has this text.
fn point_at(app: &mut App, needle: &str) {
    let text = render(app, 140, 50);
    let list = app.shared.hits.list;
    let row = (list.top()..list.bottom()).find(|y| {
        let line = text.lines().nth(usize::from(*y)).unwrap();
        let row = line.chars().skip(list.x.into()).take(list.width.into());
        row.collect::<String>().contains(needle)
    });
    let y = row.unwrap_or_else(|| panic!("{needle:?} is not in the list of\n{text}"));
    mouse(app, MouseEventKind::Moved, list.x + 3, y);
}

/// Moves, clicks or scrolls the mouse at a position.
fn mouse(app: &mut App, kind: MouseEventKind, x: u16, y: u16) {
    app.on_mouse(MouseEvent {
        kind,
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    });
}

/// Clicks on the first place where `needle` is drawn.
fn click(app: &mut App, needle: &str) {
    let text = render(app, 120, 40);
    let found = text
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(needle));
    let (y, line) = found.unwrap_or_else(|| panic!("{needle:?} is not in\n{text}"));
    let x = line[..line.find(needle).unwrap()].chars().count();
    mouse(
        app,
        MouseEventKind::Down(MouseButton::Left),
        x as u16,
        y as u16,
    );
}

/// A series for the tests: ID, units and yearly values.
const A: (&str, &str, &[f64]) = ("AAA", "Percent", &[4.0, 6.0, 5.0, 8.0, 7.0]);
/// Another one, with other units and much larger values.
const B: (&str, &str, &[f64]) = ("BBB", "Dollars", &[1000.0, 1200.0, 1500.0, 1400.0, 2000.0]);

mod fred_tab {
    use super::*;

    /// A `q` in a search must not quit the app.
    #[test]
    fn shortcuts_are_text_while_searching() {
        let mut t = fred_with(&[]);
        type_text(&mut t.app, "q1sv[");
        assert_eq!(t.app.fred.search.query, "q1sv[");
        assert!(!t.app.quit);
        assert_eq!(t.app.fred.plot.selected_range, Range::Y10);
        press(&mut t.app, KeyCode::Esc);
        press(&mut t.app, KeyCode::Char('1'));
        assert_eq!(t.app.fred.plot.selected_range, Range::Y1);
        press(&mut t.app, KeyCode::Char('q'));
        assert!(t.app.quit);
    }

    /// An answer to an earlier search may arrive after a new one was started.
    #[test]
    fn stale_search_results_are_ignored() {
        let mut t = fred_with(&[]);
        type_text(&mut t.app, "a");
        press(&mut t.app, KeyCode::Enter);
        press(&mut t.app, KeyCode::Char('/'));
        press(&mut t.app, KeyCode::Enter);
        t.app.on_fred(Response::Search {
            id: 1,
            result: Ok(vec![meta("OLD", "%")]),
        });
        assert!(t.app.fred.results.is_empty());
        t.app.on_fred(Response::Search {
            id: 2,
            result: Ok(vec![meta("NEW", "%")]),
        });
        assert_eq!(t.app.fred.results[0].id, "NEW");
        // Adding it twice plots it once.
        press(&mut t.app, KeyCode::Enter);
        press(&mut t.app, KeyCode::Enter);
        assert_eq!(t.app.fred.plot.series.len(), 1);
    }

    /// Scrolling text starts at its beginning, and causes no drawing if all
    /// text fits.
    #[test]
    fn marquee_restarts_on_a_new_selection() {
        let mut t = fred_with(&[A, B]);
        t.app.fred.focus = Focus::List;
        t.app.shared.marquee.active = true;
        let start = Instant::now();
        t.app.tick(start);
        assert!(t.app.tick(start + MARQUEE_STEP * 7));
        assert_eq!(t.app.shared.marquee.step, 7);
        press(&mut t.app, KeyCode::Down);
        t.app.tick(start + MARQUEE_STEP * 8);
        assert_eq!(t.app.shared.marquee.step, 0);
        t.app.shared.marquee.active = false; // everything fits: no needless redraws
        assert!(!t.app.tick(start + MARQUEE_STEP * 20));
    }

    /// Enter on a failed series asks for it again.
    #[test]
    fn failed_load_can_be_retried() {
        let mut t = fred_with(&[A]);
        t.app.on_fred(Response::Load {
            series_id: "AAA".into(),
            result: Err("offline".into()),
        });
        assert!(t.app.shared.status.contains("offline"));
        while t.fred.try_recv().is_ok() {}
        t.app.fred.focus = Focus::List;
        press(&mut t.app, KeyCode::Enter);
        assert!(matches!(t.fred.try_recv(), Ok(Request::Load { series_id }) if series_id == "AAA"));
    }

    /// Other series keep their colours, and the selection never points past the
    /// end.
    #[test]
    fn removing_reuses_the_color_and_keeps_a_valid_selection() {
        let mut t = fred_with(&[A, B]);
        t.app.fred.focus = Focus::List;
        press(&mut t.app, KeyCode::Char('d'));
        assert_eq!(t.app.fred.plot.series[0].meta.id, "BBB");
        assert_eq!(t.app.fred.plot.series[0].color, 1);
        t.app.fred.add(meta("C", "%"), true, &mut t.app.shared);
        assert_eq!(t.app.fred.plot.series[1].color, 0);
        for _ in 0..3 {
            press(&mut t.app, KeyCode::Char('d'));
        }
        assert!(t.app.fred.plot.series.is_empty());
        assert_eq!(t.app.fred.list_state.selected(), None);
    }

    /// The title tells how to read the axis, and the list which series are
    /// hidden.
    #[test]
    fn overlay_names_the_scaling() {
        let mut t = fred_with(&[A, B]);
        assert!(render(&mut t.app, 120, 30).contains("Indexed (Jan 2020 = 100)"));
        t.app.fred.plot.series[1].visible = false;
        let text = render(&mut t.app, 120, 30);
        assert!(text.contains("10Y · Percent"));
        assert!(text.contains("BBB hidden"));
    }

    /// Each chart has its own title. On a low screen, only some of them are
    /// shown.
    #[test]
    fn separate_shows_units_and_scrolls() {
        let mut t = fred_with(&[A, B]);
        t.app.fred.plot.view = View::Separate;
        let text = render(&mut t.app, 120, 30);
        assert!(text.contains("AAA  7  2024-01-01  Percent"), "{text}");
        assert!(text.contains("BBB  2,000  2024-01-01  Dollars"), "{text}");

        t.app.fred.plot.chart_scroll = 99;
        let text = render(&mut t.app, 120, 19);
        assert!(text.contains("charts 2-2 of 2"), "{text}");
        assert!(!text.contains("AAA  7"));
        assert_eq!(t.app.fred.plot.chart_scroll, 1);
    }

    /// Both views say so if nothing lies in the range.
    #[test]
    fn range_without_data() {
        let mut t = fred_with(&[A]);
        t.app.shared.today = "2040-01-01".parse().unwrap();
        for view in [View::Overlay, View::Separate] {
            t.app.fred.plot.view = view;
            let text = render(&mut t.app, 120, 30);
            assert!(text.contains("No data in this range"));
            assert!(text.contains("AAA no data"));
        }
    }

    /// The first and the last column give the first and the last date.
    #[test]
    fn hover_reads_values_at_the_edges() {
        let mut t = fred_with(&[A, B]);
        t.app.fred.plot.selected_range = Range::Max;
        render(&mut t.app, 120, 30);
        let plot = t.app.shared.hits.plot;
        mouse(
            &mut t.app,
            MouseEventKind::Moved,
            plot.x + GUTTER,
            plot.y + 3,
        );
        assert!(render(&mut t.app, 120, 30).contains("2020-01-01  AAA 4  BBB 1,000"));
        mouse(
            &mut t.app,
            MouseEventKind::Moved,
            plot.right() - 1,
            plot.y + 3,
        );
        assert!(render(&mut t.app, 120, 30).contains("2024-06-01  AAA 7  BBB 2,000"));
    }

    /// The series that the mouse points at in the list is thicker, and the
    /// others get dark. A hidden one has no line, so then nothing changes.
    #[test]
    fn pointing_at_a_series_makes_it_stand_out() {
        let mut t = fred_with(&[A, B]);
        // A and B, and their dark colours.
        let colors = [
            Color::LightCyan,
            Color::LightYellow,
            Color::Rgb(40, 95, 95),
            Color::Rgb(95, 90, 40),
        ];
        let [a, b, dark_a, dark_b] = count_colors(&mut t.app, colors);
        assert!(a > 0 && b > 0);
        assert_eq!((dark_a, dark_b), (0, 0));

        point_at(&mut t.app, "BBB");
        let [lit_a, lit_b, dark_a, dark_b] = count_colors(&mut t.app, colors);
        assert_eq!((lit_a, dark_b), (0, 0));
        assert!(dark_a > 0 && lit_b >= b, "{lit_b} {b}");

        point_at(&mut t.app, "AAA");
        let [lit_a, lit_b, dark_a, dark_b] = count_colors(&mut t.app, colors);
        assert_eq!((lit_b, dark_a), (0, 0));
        assert!(dark_b > 0 && lit_a >= a, "{lit_a} {a}");

        // Below the last row, and at a hidden series.
        let list = t.app.shared.hits.list;
        mouse(&mut t.app, MouseEventKind::Moved, list.x, list.bottom());
        assert_eq!(count_colors(&mut t.app, colors), [a, b, 0, 0]);
        t.app.fred.plot.series[1].visible = false;
        point_at(&mut t.app, "BBB");
        let [a, _, dark_a, _] = count_colors(&mut t.app, colors);
        assert!(a > 0 && dark_a == 0);
    }

    /// Pointing at a series scrolls to its chart, but only for as long as the
    /// mouse is there.
    #[test]
    fn pointing_brings_a_separate_chart_into_view() {
        let mut t = fred_with(&[A, B]);
        t.app.fred.plot.view = View::Separate;
        assert!(render(&mut t.app, 120, 19).contains("charts 1-1 of 2"));
        let list = t.app.shared.hits.list;
        mouse(&mut t.app, MouseEventKind::Moved, list.x, list.y + 1);
        let text = render(&mut t.app, 120, 19);
        assert!(text.contains("charts 2-2 of 2"), "{text}");
        mouse(&mut t.app, MouseEventKind::Moved, 0, 0);
        assert!(render(&mut t.app, 120, 19).contains("charts 1-1 of 2"));
    }

    /// Clicks find the right button and row, also in a list that is scrolled.
    #[test]
    fn clicks_hit_what_is_drawn() {
        let mut t = fred_with(&[A, B]);
        t.app.fred.results = (0..40).map(|i| meta(&format!("R{i}"), "%")).collect();
        t.app.fred.results_state.select(Some(30)); // scrolled down
        click(&mut t.app, " Separate ");
        assert_eq!(t.app.fred.plot.view, View::Separate);
        click(&mut t.app, " 2Y ");
        assert_eq!(t.app.fred.plot.selected_range, Range::Y2);
        click(&mut t.app, "● BBB");
        assert!(!t.app.fred.plot.series[1].visible);
        click(&mut t.app, "R29 title"); // second row of the item
        assert_eq!(t.app.fred.plot.series.last().unwrap().meta.id, "R29");
    }
}

/// Drawing outside the screen would crash the app, so this tries odd sizes.
#[test]
fn every_tab_draws_at_any_size() {
    let dir = TempDir::new("sizes");
    for tab in Tab::ALL {
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        t.app.open_tab(tab);
        for (w, h) in [(1, 1), (30, 5), (60, 17), (61, 18), (80, 24), (300, 100)] {
            render(&mut t.app, w, h);
        }
        assert!(render(&mut t.app, 30, 5).contains("Please enlarge"));
        assert!(render(&mut t.app, 60, 17).contains("F6 13F"));
    }
    let mut t = fred_with(&[]);
    assert!(render(&mut t.app, 100, 30).contains("Search for a series"));
}

/// By function key, by bracket and by mouse.
#[test]
fn switching_tabs() {
    let mut t = fred_with(&[]);
    press(&mut t.app, KeyCode::F(3)); // works while typing too
    assert_eq!(t.app.tab, Tab::Stocks);
    press(&mut t.app, KeyCode::Esc);
    press(&mut t.app, KeyCode::Char(']'));
    assert_eq!(t.app.tab, Tab::Fundamentals);
    click(&mut t.app, "F2 FRED");
    assert_eq!(t.app.tab, Tab::Fred);
}

/// Without a Tiingo key, the tabs for stocks say how to add one.
#[test]
fn without_a_key_the_new_tabs_only_explain() {
    let (fred, _rx) = channel();
    let mut app = App::new(Setup {
        fred,
        stocks: Senders::default(),
        today: "2024-06-01".parse().unwrap(),
        session: None,
        reports_dir: "unused".into(),
        lists_path: None,
    });
    for (tab, key) in [
        (Tab::Stocks, "TIINGO_KEY"),
        (Tab::Fundamentals, "TIINGO_KEY"),
        (Tab::Etfs, "SEC_CONTACT"),
        (Tab::Firms, "SEC_CONTACT"),
    ] {
        app.open_tab(tab);
        let text = render(&mut app, 120, 30);
        assert!(text.contains(key), "{text}");
    }
}

mod lists_tab {
    use super::*;

    /// The IDs of the plotted FRED series.
    fn ids(t: &Test) -> Vec<String> {
        let series = t.app.fred.plot.series.iter();
        series.map(|p| p.meta.id.clone()).collect()
    }

    /// Selects a list by its name.
    fn select(t: &mut Test, name: &str) {
        t.app.open_tab(Tab::Lists);
        let lists = t.app.lists.library.all();
        let index = lists.iter().position(|l| l.name == name);
        t.app.lists.list_state.select(Some(index.expect(name)));
    }

    /// Looking at lists downloads nothing.
    #[test]
    fn it_opens_first_and_shows_what_is_in_a_list() {
        let mut t = setup(None, Path::new("unused"));
        assert_eq!(t.app.tab, Tab::Lists);
        let text = render(&mut t.app, 140, 40);
        for part in ["Vanguard sector ETFs", "How fast prices rise", "CPIAUCSL"] {
            assert!(text.contains(part), "{part} {text}");
        }
        // The contents scroll on a small screen.
        assert!(!render(&mut t.app, 80, 24).contains("MICH"));
        press(&mut t.app, KeyCode::Tab);
        press(&mut t.app, KeyCode::End);
        assert!(render(&mut t.app, 80, 24).contains("MICH"));
        press(&mut t.app, KeyCode::Tab);
        press(&mut t.app, KeyCode::Down);
        assert!(render(&mut t.app, 140, 40).contains("GDPNow"));
        assert!(t.fred.try_recv().is_err(), "nothing is loaded unasked");
    }

    /// Asks before it replaces series that are in no list.
    #[test]
    fn loading_replaces_only_what_is_saved_in_a_list() {
        let mut t = fred_with(&[A, B]);
        select(&mut t, "Bonds");
        press(&mut t.app, KeyCode::Enter);
        let text = render(&mut t.app, 80, 24);
        assert!(text.contains("Replace the unsaved 2 series"), "{text}");
        assert!(text.contains("other = no"), "{text}");
        press(&mut t.app, KeyCode::Esc);
        assert_eq!(ids(&t), ["AAA", "BBB"]);

        press(&mut t.app, KeyCode::Enter);
        press(&mut t.app, KeyCode::Char('y'));
        assert_eq!(t.app.tab, Tab::Fred);
        assert_eq!(t.app.fred.plot.series.len(), 15);
        let visible = t.app.fred.plot.series.iter().filter(|p| p.visible).count();
        assert_eq!(visible, 3);
        assert!(render(&mut t.app, 120, 30).contains("List: Bonds"));

        // Now there is nothing to lose, so it does not ask.
        select(&mut t, "GDP components");
        press(&mut t.app, KeyCode::Enter);
        assert_eq!(ids(&t)[0], "GDP");
        select(&mut t, "GDP indicators");
        press(&mut t.app, KeyCode::Char('a'));
        assert_eq!(t.app.fred.plot.series.len(), 15 + 12 - 1); // both have GDP
        assert!(render(&mut t.app, 120, 30).contains("List: GDP components (changed)"));
    }

    /// A series that is plotted already is not downloaded again.
    #[test]
    fn loading_keeps_data_that_is_there() {
        let mut t = fred_with(&[("DGS2", "Percent", &[1.0, 2.0])]);
        while t.fred.try_recv().is_ok() {}
        select(&mut t, "Bonds");
        press(&mut t.app, KeyCode::Enter);
        press(&mut t.app, KeyCode::Char('y'));
        assert_eq!(t.app.fred.plot.get("DGS2").unwrap().points().len(), 2);
        assert_eq!(t.fred.try_iter().count(), 14);
    }

    /// Changes a premade list, restarts, and brings the original back.
    #[test]
    fn a_list_is_overwritten_and_restored() {
        let dir = TempDir::new("overwrite");
        let mut t = setup(None, &dir.0);
        select(&mut t, "Bonds");
        press(&mut t.app, KeyCode::Enter);
        press(&mut t.app, KeyCode::Char('d')); // removes DGS2
        press(&mut t.app, KeyCode::Char('S'));
        let text = render(&mut t.app, 80, 24);
        assert!(
            text.contains("Overwrites this list: 15 series -> 14 series"),
            "{text}"
        );
        press(&mut t.app, KeyCode::Tab);
        t.app
            .on_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        type_text(&mut t.app, "My quick Slist?");
        press(&mut t.app, KeyCode::Enter);
        assert_eq!(t.app.shared.status, "Saved \"Bonds\" with 14 series");
        assert!(!t.app.quit);

        // It is there after a restart, and what was loaded is known.
        let mut t = setup(Some(t.app.session()), &dir.0);
        select(&mut t, "Bonds");
        let text = render(&mut t.app, 140, 40);
        assert!(text.contains("My quick Slist?"), "{text}");
        assert!(text.contains("● Bonds  FRED, yours, loaded"), "{text}");
        press(&mut t.app, KeyCode::Char('d'));
        press(&mut t.app, KeyCode::Char('y'));
        assert_eq!(t.app.lists.selected().unwrap().items().len(), 15);
        press(&mut t.app, KeyCode::Char('d'));
        assert!(t.app.shared.status.contains("cannot be deleted"));
    }

    /// The form refuses an empty name, and one that a list for the other tab
    /// has.
    #[test]
    fn new_lists_need_a_free_name() {
        let dir = TempDir::new("names");
        let mut t = setup(None, &dir.0);
        select(&mut t, "Inflation");
        press(&mut t.app, KeyCode::Char('S'));
        assert!(t.app.shared.status.contains("nothing in FRED"));
        t.app.fred.add(meta("AAA", "%"), true, &mut t.app.shared);
        press(&mut t.app, KeyCode::Char('S'));
        press(&mut t.app, KeyCode::Enter); // without a name
        assert!(render(&mut t.app, 60, 17).contains("Type a name"));
        type_text(&mut t.app, "vanguard sector etfs");
        press(&mut t.app, KeyCode::Enter);
        assert!(render(&mut t.app, 80, 24).contains("is a list for Stocks"));
        let clear = KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL);
        t.app.on_key(clear);
        type_text(&mut t.app, "bonds");
        assert!(render(&mut t.app, 80, 24).contains("Replaces ANOTHER list"));
        type_text(&mut t.app, " of mine");
        press(&mut t.app, KeyCode::Enter);
        assert!(t.app.lists.form.is_none());
        assert_eq!(t.app.lists.selected().unwrap().name, "bonds of mine");
        press(&mut t.app, KeyCode::Char('d'));
        press(&mut t.app, KeyCode::Char('n'));
        assert!(t.app.lists.library.find("bonds of mine").is_some());
        press(&mut t.app, KeyCode::Char('d'));
        press(&mut t.app, KeyCode::Char('y'));
        assert!(t.app.lists.library.find("bonds of mine").is_none());
        // The series are in no list any more, so replacing them asks again.
        press(&mut t.app, KeyCode::Up);
        select(&mut t, "Bonds");
        press(&mut t.app, KeyCode::Enter);
        assert!(t.app.lists.is_asking());
    }

    /// A list of symbols is loaded, plotted and saved again.
    #[test]
    fn etfs_go_to_the_stocks_tab() {
        let dir = TempDir::new("etfs");
        let mut t = symbols_open(Tab::Stocks, &dir.0);
        press(&mut t.app, KeyCode::Enter); // plot IBM
        select(&mut t, "Vanguard sector ETFs");
        press(&mut t.app, KeyCode::Enter);
        press(&mut t.app, KeyCode::Char('y'));
        assert_eq!(t.app.tab, Tab::Stocks);
        let asked = answer_all(&mut t, company);
        assert_eq!(
            asked.iter().filter(|(id, _)| id.starts_with('V')).count(),
            11
        );
        assert_eq!(t.app.stocks.plot.series.len(), 11);
        let text = render(&mut t.app, 140, 40);
        assert!(
            text.contains("VOX 42.00") && !text.contains("★ ● IBM"),
            "{text}"
        );
        assert!(text.contains("Indexed"), "{text}");
        assert_eq!(t.app.symbols.saved().len(), 11);

        // Loading it again takes no requests.
        select(&mut t, "Vanguard sector ETFs");
        press(&mut t.app, KeyCode::Enter);
        assert_eq!(answer_all(&mut t, company), []);
        assert!(matches!(t.app.stocks.plot.series[0].data, Data::Ready(_)));
        // Saving from Fundamentals saves the symbols.
        t.app.open_tab(Tab::Fundamentals);
        press(&mut t.app, KeyCode::Char('d'));
        press(&mut t.app, KeyCode::Char('S'));
        press(&mut t.app, KeyCode::Enter);
        assert_eq!(
            t.app.shared.status,
            "Saved \"Vanguard sector ETFs\" with 10 symbols"
        );
    }

    /// `D` empties a tab, but leaves the downloaded files.
    #[test]
    fn clearing_asks_only_about_what_is_not_saved() {
        let dir = TempDir::new("clear");
        let mut t = fred_with(&[A, B]);
        press(&mut t.app, KeyCode::Char('D')); // just text in the search box
        assert_eq!(t.app.fred.search.query, "D");
        press(&mut t.app, KeyCode::Esc);
        press(&mut t.app, KeyCode::Char('D'));
        let text = render(&mut t.app, 80, 24);
        assert!(
            text.contains("Clear the unsaved 2 series from FRED?"),
            "{text}"
        );
        press(&mut t.app, KeyCode::Char('n'));
        assert_eq!(ids(&t).len(), 2);
        press(&mut t.app, KeyCode::Char('D'));
        press(&mut t.app, KeyCode::Char('y'));
        assert!(ids(&t).is_empty());

        select(&mut t, "Bonds");
        press(&mut t.app, KeyCode::Char('D')); // means nothing here
        press(&mut t.app, KeyCode::Enter);
        press(&mut t.app, KeyCode::Char('D'));
        assert!(ids(&t).is_empty() && !t.app.lists.is_asking());
        assert!(!render(&mut t.app, 120, 30).contains("List: Bonds"));

        // Symbols go from both tabs, with what was open, but not their files.
        let mut t = symbols_open(Tab::Stocks, &dir.0);
        press(&mut t.app, KeyCode::Enter);
        answer_all(&mut t, company);
        t.app.open_tab(Tab::Fundamentals);
        t.app.fundamentals.open = Some(("IBM".into(), ReportKind::Dividends));
        t.app.fundamentals.focus = Focus::List;
        press(&mut t.app, KeyCode::Char('D'));
        press(&mut t.app, KeyCode::Char('y'));
        assert!(t.app.symbols.entries.is_empty() && t.app.fundamentals.open.is_none());
        assert!(t.app.stocks.plot.series.is_empty());
        render(&mut t.app, 80, 24);
        assert!(dir.0.join("IBM/prices.csv").exists());
    }

    /// The first click only selects a list.
    #[test]
    fn a_second_click_loads() {
        let mut t = setup(None, Path::new("unused"));
        click(&mut t.app, "GDP components  FRED");
        assert_eq!(t.app.tab, Tab::Lists);
        click(&mut t.app, "● GPDI");
        assert_eq!(t.app.lists.item_state.selected(), Some(2));
        click(&mut t.app, "GDP components  FRED");
        assert_eq!(t.app.tab, Tab::Fred);
        assert_eq!(ids(&t).len(), 15);
    }
}

mod stocks_tab {
    use super::*;

    /// How far the download of IBM's prices is.
    fn data(t: &Test) -> &Data {
        &t.app.stocks.plot.get("IBM").unwrap().data
    }

    /// Hiding, showing and restarting must not use up requests.
    #[test]
    fn prices_are_fetched_once_and_kept_for_the_day() {
        let dir = TempDir::new("prices");
        let mut t = symbols_open(Tab::Stocks, &dir.0);
        assert_eq!(answer_all(&mut t, company), []);
        press(&mut t.app, KeyCode::Enter);
        assert_eq!(*data(&t), Data::Loading);
        press(&mut t.app, KeyCode::Enter); // hides it
        press(&mut t.app, KeyCode::Char('r')); // already loading
        press(&mut t.app, KeyCode::Enter);
        assert_eq!(answer_all(&mut t, company), ibm(&[Source::Tiingo]));
        let text = render(&mut t.app, 120, 30);
        assert!(text.contains("● IBM 42.00 +5.00%"), "{text}"); // not -47.5%
        assert!(text.contains("Symbols · 2026-02-10"), "{text}");

        // After a restart they come from the file.
        press(&mut t.app, KeyCode::Char('w'));
        let mut t = setup(Some(t.app.session()), &dir.0);
        t.app.open_tab(Tab::Stocks);
        assert!(matches!(data(&t), Data::Ready(points) if points.len() == 3));
        assert_eq!(answer_all(&mut t, company), []);
        press(&mut t.app, KeyCode::Char('r')); // unless asked for new ones
        assert_eq!(answer_all(&mut t, company), ibm(&[Source::Tiingo]));
    }

    /// Prices from days ago are better than none, also when there is no
    /// connection.
    #[test]
    fn older_prices_are_shown_while_new_ones_load() {
        let dir = TempDir::new("older_prices");
        save_ibm(&dir.0, Source::Tiingo);
        age_ibm(&dir.0, Source::Tiingo, 5);
        let mut t = symbols_open(Tab::Stocks, &dir.0);
        press(&mut t.app, KeyCode::Enter);
        assert!(matches!(data(&t), Data::Ready(_)));
        let offline = |_: &str, _| failure("no connection", false);
        assert_eq!(answer_all(&mut t, offline), ibm(&[Source::Tiingo]));
        assert!(t.app.shared.status.starts_with("Using IBM prices of"));
        assert!(matches!(data(&t), Data::Ready(_)));
        press(&mut t.app, KeyCode::Up); // does not try again by itself
        assert_eq!(answer_all(&mut t, company), []);
        press(&mut t.app, KeyCode::Down);
        press(&mut t.app, KeyCode::Char('r'));
        assert_eq!(answer_all(&mut t, company), ibm(&[Source::Tiingo]));
        assert_eq!(t.app.shared.status, "Loaded IBM prices from Tiingo");
    }

    /// Enter on a stock without prices tries again.
    #[test]
    fn a_failed_download_is_retried_with_enter() {
        let dir = TempDir::new("retry");
        let mut t = symbols_open(Tab::Stocks, &dir.0);
        press(&mut t.app, KeyCode::Enter);
        answer_all(&mut t, |_, _| failure("no connection", false));
        assert_eq!(*data(&t), Data::Failed);
        press(&mut t.app, KeyCode::Enter);
        assert_eq!(answer_all(&mut t, company), ibm(&[Source::Tiingo]));
        assert!(matches!(data(&t), Data::Ready(_)));
    }

    /// Separate charts show the prices as they were on the day.
    #[test]
    fn prices_are_split_adjusted_in_the_overlay_only() {
        let dir = TempDir::new("adjusted");
        let mut t = symbols_open(Tab::Stocks, &dir.0);
        press(&mut t.app, KeyCode::Enter);
        answer_all(&mut t, company);
        let stock = t.app.stocks.plot.get("IBM").unwrap();
        let values = |view| -> Vec<f64> { stock.points_in(view).iter().map(|p| p.value).collect() };
        assert_eq!(values(View::Overlay), [40.0, 40.0, 42.0]);
        assert_eq!(values(View::Separate), [80.0, 80.0, 42.0]);
        assert!(render(&mut t.app, 140, 30).contains("USD · split-adjusted"));
        press(&mut t.app, KeyCode::Char('v'));
        assert!(!render(&mut t.app, 140, 30).contains("split-adjusted"));
    }

    /// Symbols without a star are gone after a restart, and so are their plots.
    #[test]
    fn only_saved_symbols_are_remembered() {
        let mut t = symbols_open(Tab::Stocks, Path::new("unused"));
        press(&mut t.app, KeyCode::Enter); // plot IBM
        press(&mut t.app, KeyCode::Char('w')); // save IBM, but not QQQ
        let mut t = setup(Some(t.app.session()), Path::new("unused"));
        assert_eq!(t.app.tab, Tab::Lists); // always first
        t.app.open_tab(Tab::Stocks);
        assert_eq!(t.app.symbols.saved(), [symbol("IBM", "Equity")]);
        // Plotted stocks are kept up to date without asking.
        let offline = |_: &str, _| failure("no connection", false);
        assert_eq!(answer_all(&mut t, offline), ibm(&[Source::Tiingo]));
    }

    /// The IDs of the stocks that are showing.
    fn showing(t: &Test) -> Vec<&str> {
        let visible = t.app.stocks.plot.series.iter().filter(|p| p.visible);
        visible.map(|p| p.meta.id.as_str()).collect()
    }

    /// `a` hides all if any is showing, and otherwise shows all.
    #[test]
    fn all_stocks_on_and_off() {
        let dir = TempDir::new("all");
        let mut t = symbols_open(Tab::Stocks, &dir.0);
        press(&mut t.app, KeyCode::Enter);
        assert_eq!(showing(&t), ["IBM"]);
        press(&mut t.app, KeyCode::Char('a'));
        assert!(showing(&t).is_empty());
        press(&mut t.app, KeyCode::Char('a'));
        assert_eq!(showing(&t), ["IBM", "QQQ"]);
        answer_all(&mut t, company);
        assert!(render(&mut t.app, 120, 30).contains("● QQQ"));
        // Off and on again needs no download.
        press(&mut t.app, KeyCode::Char('a'));
        press(&mut t.app, KeyCode::Char('a'));
        assert_eq!(showing(&t).len(), 2);
        assert_eq!(answer_all(&mut t, company), []);
        // In the search box it is just a letter.
        press(&mut t.app, KeyCode::Char('/'));
        press(&mut t.app, KeyCode::Char('a'));
        assert_eq!(showing(&t).len(), 2);
    }

    /// Hiding all saves the requests that have not been sent.
    #[test]
    fn hiding_all_stops_downloads() {
        let dir = TempDir::new("all-stop");
        let mut t = symbols_open(Tab::Stocks, &dir.0);
        press(&mut t.app, KeyCode::Char('a'));
        press(&mut t.app, KeyCode::Char('a'));
        // Only the one that was on its way.
        assert_eq!(answer_all(&mut t, company).len(), 1);
        press(&mut t.app, KeyCode::Char('a'));
        assert_eq!(answer_all(&mut t, company).len(), 1);
        let loaded = t.app.stocks.plot.series.iter();
        assert_eq!(
            loaded.filter(|p| matches!(p.data, Data::Ready(_))).count(),
            2
        );
    }

    /// Showing all tries those again that failed.
    #[test]
    fn showing_all_retries_what_failed() {
        let dir = TempDir::new("all-failed");
        let mut t = symbols_open(Tab::Stocks, &dir.0);
        press(&mut t.app, KeyCode::Char('a'));
        answer_all(&mut t, |_, _| failure("no connection", false));
        press(&mut t.app, KeyCode::Char('a'));
        assert_eq!(answer_all(&mut t, company), []);
        press(&mut t.app, KeyCode::Char('a'));
        assert_eq!(answer_all(&mut t, company).len(), 2);
    }

    /// A long list could use up Tiingo's hourly limit, so there is a question.
    #[test]
    fn showing_many_stocks_asks_first() {
        let dir = TempDir::new("all-many");
        let mut t = symbols_open(Tab::Stocks, &dir.0);
        press(&mut t.app, KeyCode::Enter); // IBM is here then
        answer_all(&mut t, company);
        press(&mut t.app, KeyCode::Enter);
        for i in 0..30 {
            t.app.symbols.entries.push(crate::symbols::Entry {
                symbol: symbol(&format!("CO{i:02}"), "Equity"),
                saved: false,
            });
        }
        let question =
            "Download 31 stocks? The limit is 50 an hour. y = yes, o = only 1 here, other = no";
        press(&mut t.app, KeyCode::Char('a'));
        assert!(render(&mut t.app, 85, 30).contains(question));
        press(&mut t.app, KeyCode::Char('q')); // no, and does not quit
        assert!(!t.app.quit && showing(&t).is_empty());

        press(&mut t.app, KeyCode::Char('a'));
        press(&mut t.app, KeyCode::Char('o'));
        assert_eq!(showing(&t), ["IBM"]);
        assert_eq!(answer_all(&mut t, company), []);

        press(&mut t.app, KeyCode::Char('a'));
        press(&mut t.app, KeyCode::Char('a'));
        press(&mut t.app, KeyCode::Char('y'));
        assert_eq!(showing(&t).len(), 32);
        assert_eq!(answer_all(&mut t, company).len(), 31);
        render(&mut t.app, 120, 30);
    }

    /// A symbol removed in Fundamentals is gone from Stocks too.
    #[test]
    fn removing_a_symbol_clears_it_everywhere() {
        let dir = TempDir::new("remove");
        let mut t = symbols_open(Tab::Stocks, &dir.0);
        press(&mut t.app, KeyCode::Enter);
        press(&mut t.app, KeyCode::F(4));
        press(&mut t.app, KeyCode::Esc);
        press(&mut t.app, KeyCode::Tab);
        press(&mut t.app, KeyCode::Down);
        press(&mut t.app, KeyCode::Down);
        press(&mut t.app, KeyCode::Char('d'));
        assert_eq!(t.app.symbols.entries.len(), 1);
        press(&mut t.app, KeyCode::F(3));
        assert!(t.app.stocks.plot.series.is_empty());
        assert_eq!(t.app.stocks.list_state.selected(), Some(0));
    }
}

mod fundamentals_tab {
    use super::*;

    /// The report that most of these tests open.
    const KIND: ReportKind = ReportKind::IncomeStatement;

    /// Opens IBM's income statement from the list.
    fn open_report(t: &mut Test) {
        press(&mut t.app, KeyCode::Down);
        press(&mut t.app, KeyCode::Enter);
    }

    /// Follows one report from the request to the file and the screen.
    #[test]
    fn loads_saves_and_shows_a_report() {
        let dir = TempDir::new("show");
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        open_report(&mut t);
        assert!(render(&mut t.app, 120, 40).contains("Loading..."));
        assert_eq!(answer_all(&mut t, company), ibm(&[Source::Sec]));
        let csv = std::fs::read_to_string(dir.0.join("IBM/income_statement_annual.csv")).unwrap();
        assert!(
            csv.starts_with(
                "fiscalDateEnding,totalRevenue,netIncome\n2025-12-31,67000000000,100\n"
            ),
            "{csv}"
        );

        let text = render(&mut t.app, 120, 40);
        assert!(
            text.contains("IBM · Income statement · Annual · the SEC"),
            "{text}"
        );
        assert!(text.contains("2025-12-31  2024-12-31"), "{text}");
        assert!(text.contains("67.00B      62.00B"), "{text}");
        assert!(
            text.contains("Total revenue  67,000,000,000  2025-12-31"),
            "{text}"
        );

        press(&mut t.app, KeyCode::Char('a'));
        assert_eq!(t.app.fundamentals.period, Period::Quarterly);
        assert!(render(&mut t.app, 120, 40).contains("17.00B"));
        click(&mut t.app, "Net income");
        assert_eq!(
            t.app.fundamentals.selected_field(&t.app.symbols).unwrap(),
            "netIncome"
        );
        // One download covered both tables and the other statements.
        open(&mut t, ReportKind::BalanceSheet);
        assert_eq!(answer_all(&mut t, company), []);
    }

    /// Only `r` asks for reports again on the same day.
    #[test]
    fn files_from_today_are_used_instead_of_a_request() {
        let dir = TempDir::new("today");
        save_ibm(&dir.0, Source::Sec);
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        open_report(&mut t);
        assert_eq!(answer_all(&mut t, company), []);
        assert!(render(&mut t.app, 120, 40).contains("67.00B"));
        press(&mut t.app, KeyCode::Char('r')); // asks for new ones anyway
        assert_eq!(answer_all(&mut t, company), ibm(&[Source::Sec]));
    }

    /// Without a connection, the older report stays on the screen.
    #[test]
    fn older_files_are_replaced_or_kept_as_a_fallback() {
        let dir = TempDir::new("older");
        save_ibm(&dir.0, Source::Sec);
        age_ibm(&dir.0, Source::Sec, 3);
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        open_report(&mut t);
        assert!(render(&mut t.app, 120, 40).contains("67.00B")); // shown meanwhile
        let offline = |_: &str, _| failure("no connection", false);
        assert_eq!(answer_all(&mut t, offline), ibm(&[Source::Sec]));
        assert!(t.app.shared.status.starts_with("Using IBM reports of"));
        assert!(render(&mut t.app, 120, 40).contains("67.00B"));

        press(&mut t.app, KeyCode::Esc);
        press(&mut t.app, KeyCode::Enter); // try again
        assert_eq!(answer_all(&mut t, company), ibm(&[Source::Sec]));
        assert_eq!(t.app.shared.status, "Loaded IBM reports from the SEC");
    }

    /// A set of files with one missing is downloaded again as a whole.
    #[test]
    fn files_of_earlier_versions_are_replaced() {
        let dir = TempDir::new("versions");
        // Statements used to come from elsewhere, and without share counts.
        save_ibm(&dir.0, Source::Sec);
        std::fs::remove_file(dir.0.join("IBM/shares_annual.csv")).unwrap();
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        open_report(&mut t);
        assert!(render(&mut t.app, 120, 40).contains("Loading..."));
        assert_eq!(answer_all(&mut t, company), ibm(&[Source::Sec]));
    }

    /// Any key but `y` means no.
    #[test]
    fn deleting_the_cache_needs_confirming() {
        let dir = TempDir::new("confirm");
        save_ibm(&dir.0, Source::Sec);
        std::fs::write(dir.0.join("IBM/earnings_annual.csv"), "old").unwrap();
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        open_report(&mut t);
        press(&mut t.app, KeyCode::Esc);
        press(&mut t.app, KeyCode::Char('x'));
        assert!(t.app.shared.status.contains("IBM?"));
        press(&mut t.app, KeyCode::Char('q')); // means no, and does not quit
        assert!(!t.app.quit);
        assert!(dir.0.join("IBM").exists());
        for key in ['x', 'X'] {
            save_ibm(&dir.0, Source::Tiingo);
            press(&mut t.app, KeyCode::Char(key));
            press(&mut t.app, KeyCode::Char('y'));
            assert!(!dir.0.join("IBM").exists());
            assert!(t.app.shared.status.starts_with("Deleted "));
        }
        assert!(t.app.fundamentals.open.is_none());
        press(&mut t.app, KeyCode::Enter); // now it is fetched again
        assert_eq!(answer_all(&mut t, company), ibm(&[Source::Sec]));
    }

    /// `?` explains the terms of the open report, and all can be reached.
    #[test]
    fn the_terms_on_display_are_explained() {
        let dir = TempDir::new("terms");
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        press(&mut t.app, KeyCode::Char('?'));
        assert!(t.app.shared.status.contains("Open a report first"));
        open_report(&mut t);
        answer_all(&mut t, company);
        press(&mut t.app, KeyCode::Char('?'));
        let text = render(&mut t.app, 120, 40);
        assert!(text.contains("Income statement explained"), "{text}");
        assert!(text.contains("All sales, before any costs"), "{text}");
        assert!(
            !text.contains("67.00B") && !text.contains("Goodwill"),
            "{text}"
        );

        // The selection is the same as in the table.
        press(&mut t.app, KeyCode::Down);
        press(&mut t.app, KeyCode::Esc);
        assert!(render(&mut t.app, 120, 40).contains("Net income  100"));
        assert_eq!(t.app.fundamentals.focus, Focus::Table);

        click(&mut t.app, "[?]");
        assert!(render(&mut t.app, 120, 40).contains("explained"));
        press(&mut t.app, KeyCode::Up);
        click(&mut t.app, "[x]");
        assert!(render(&mut t.app, 120, 40).contains("67.00B"));

        // All ratios can be reached on a small screen, also when comparing.
        t.app.fundamentals.compared = vec!["IBM".into()];
        open(&mut t, ReportKind::Ratios);
        answer_all(&mut t, company);
        press(&mut t.app, KeyCode::Char('c'));
        press(&mut t.app, KeyCode::Char('?'));
        assert!(!render(&mut t.app, 60, 17).contains("P/E ratio"));
        for field in t.app.fundamentals.fields(&t.app.symbols) {
            let term = ui::format::humanize(&field);
            let text = render(&mut t.app, 60, 17);
            assert!(text.contains(&term), "{term} {text}");
            press(&mut t.app, KeyCode::Down);
        }
        // In the search box it is just a character.
        press(&mut t.app, KeyCode::Char('/'));
        press(&mut t.app, KeyCode::Char('?'));
        assert!(t.app.symbols.search.query.ends_with('?'));
    }

    /// The key hints must not be cut off at 80 columns.
    #[test]
    fn hints_fit_a_small_terminal() {
        let mut app = setup(None, Path::new("unused")).app;
        for (tab, end) in [
            (Tab::Lists, "F1-F6"),
            (Tab::Fred, "e csv"),
            (Tab::Stocks, "v view"),
        ] {
            app.open_tab(tab);
            app.fred.focus = Focus::List;
            app.stocks.focus = Focus::List;
            let text = render(&mut app, 80, 24);
            assert!(text.trim_end().ends_with(end), "{text}");
        }
        let mut tab = crate::tabs::fundamentals::Fundamentals::default();
        let dcf = ("IBM".to_string(), ReportKind::Dcf);
        for (comparing, open) in [
            (false, None),
            (true, None),
            (false, Some(dcf.clone())),
            (true, Some(dcf)),
        ] {
            tab.comparing = comparing;
            tab.open = open;
            for focus in [Focus::Search, Focus::Results, Focus::List, Focus::Table] {
                tab.focus = focus;
                let hint = ui::fundamentals::hints(&tab);
                assert!(hint.chars().count() <= 80, "{hint}");
            }
        }
    }

    /// Tries the arrow keys, page keys and wheel in a list that is longer than
    /// the screen.
    #[test]
    fn symbols_and_reports_scroll_and_fold() {
        let mut t = symbols_open(Tab::Fundamentals, Path::new("unused"));
        for i in 0..20 {
            t.app.symbols.entries.push(crate::symbols::Entry {
                symbol: symbol(&format!("CO{i:02}"), "Equity"),
                saved: true,
            });
        }
        let selected = |t: &Test| t.app.fundamentals.selected_id(&t.app.symbols).unwrap();
        let count = |t: &Test| t.app.fundamentals.rows(&t.app.symbols).len();
        let reports = ReportKind::LISTED.len();

        press(&mut t.app, KeyCode::Left);
        assert_eq!(count(&t), 22);
        let text = render(&mut t.app, 80, 24);
        assert!(text.contains("CO00") && !text.contains("CO19"), "{text}");
        assert!(text.contains('█'), "no scrollbar in {text}");
        for _ in 0..30 {
            press(&mut t.app, KeyCode::Down);
            render(&mut t.app, 80, 24);
        }
        assert!(selected(&t).starts_with("CO19"));
        assert!(render(&mut t.app, 80, 24).contains("CO19"));

        // Opening the last one brings its reports into view.
        press(&mut t.app, KeyCode::Right);
        press(&mut t.app, KeyCode::Right); // open already
        assert_eq!(count(&t), 22 + reports);
        let text = render(&mut t.app, 80, 40);
        assert!(text.contains("CO19") && text.contains("Ratios"), "{text}");
        press(&mut t.app, KeyCode::End);
        assert!(selected(&t).starts_with("CO19 Report"));
        press(&mut t.app, KeyCode::Left); // from a report
        assert_eq!(count(&t), 22);
        assert_eq!(selected(&t), "CO19 Symbol(21)");

        // All but the fund.
        press(&mut t.app, KeyCode::Char('+'));
        assert_eq!(count(&t), 22 + 21 * reports);
        assert_eq!(selected(&t), "CO19 Symbol(21)");
        render(&mut t.app, 80, 24);
        press(&mut t.app, KeyCode::PageUp);
        assert!(selected(&t).starts_with("CO18"));
        press(&mut t.app, KeyCode::Char('-'));
        assert_eq!(selected(&t), "CO18 Symbol(20)");
        // The list is full again, not scrolled past its end.
        let text = render(&mut t.app, 80, 24);
        assert!(text.contains("CO19") && text.contains("CO14"), "{text}");
        press(&mut t.app, KeyCode::Home);
        assert!(selected(&t).starts_with("QQQ"));

        // The wheel does the same.
        render(&mut t.app, 80, 24);
        let list = t.app.shared.hits.list;
        for _ in 0..21 {
            mouse(&mut t.app, MouseEventKind::ScrollDown, list.x, list.y);
        }
        assert!(render(&mut t.app, 80, 24).contains("CO19"));
    }

    /// Enter on a fund says why it cannot be expanded.
    #[test]
    fn funds_have_no_reports() {
        let mut t = symbols_open(Tab::Fundamentals, Path::new("unused"));
        press(&mut t.app, KeyCode::Up);
        press(&mut t.app, KeyCode::Enter);
        assert!(
            t.app
                .shared
                .status
                .contains("QQQ is not a company stock (ETF)")
        );
        let text = render(&mut t.app, 120, 40);
        assert_eq!(text.matches("Balance sheet").count(), 1); // only IBM's
    }

    /// Going right stops at the oldest year.
    #[test]
    fn periods_scroll_within_bounds() {
        let dir = TempDir::new("periods");
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        open_report(&mut t);
        let years: Vec<String> = (2000..2026).rev().map(|y| format!("{y}-12-31,5")).collect();
        let years: Vec<&str> = years.iter().map(String::as_str).collect();
        answer_all(&mut t, |symbol, source| {
            let mut reports = company(symbol, source)?;
            reports[0].1 = sheet("fiscalDateEnding,totalRevenue", &years);
            Ok(reports)
        });
        for _ in 0..50 {
            press(&mut t.app, KeyCode::Right);
        }
        let text = render(&mut t.app, 120, 40);
        assert!(
            text.contains("2000-12-31") && text.contains("of 26"),
            "{text}"
        );
        press(&mut t.app, KeyCode::Left); // takes effect at once
        assert!(!render(&mut t.app, 120, 40).contains("2000-12-31"));
    }

    /// Moves to a report of the first expanded symbol, IBM, and opens it.
    fn open(t: &mut Test, kind: ReportKind) {
        t.app.fundamentals.focus = Focus::List;
        let rows = t.app.fundamentals.rows(&t.app.symbols);
        let row = rows
            .iter()
            .position(|r| matches!(r, crate::tabs::fundamentals::Row::Report(_, k) if *k == kind));
        t.app.fundamentals.list_state.select(row);
        press(&mut t.app, KeyCode::Enter);
    }

    /// Ratios need reports from the SEC and prices from Tiingo.
    #[test]
    fn ratios_use_both_sources_and_are_worked_out_again_after_a_restart() {
        let dir = TempDir::new("ratios");
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        open(&mut t, ReportKind::Ratios);
        assert!(render(&mut t.app, 140, 40).contains("Loading..."));
        let both = ibm(&[Source::Sec, Source::Tiingo]);
        assert_eq!(answer_all(&mut t, company), both);
        let price_to_earnings = "P/E ratio                                     20 ";
        let text = render(&mut t.app, 140, 60);
        for shown in ["Net margin %", price_to_earnings, "Annual · calculated"] {
            assert!(text.contains(shown), "{shown} {text}"); // 80 / 4, before the split
        }
        assert!(dir.0.join("IBM/ratios_annual.csv").exists());

        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        open(&mut t, ReportKind::Ratios);
        assert_eq!(answer_all(&mut t, company), []);
        assert!(render(&mut t.app, 140, 60).contains(price_to_earnings));
    }

    /// The made-up company, but reporting in Danish kroner. A dollar costs 7.
    fn danish(symbol: &str, source: Source) -> Result<NewReports, Failure> {
        if source == Source::Fred {
            assert_eq!(symbol, "DKK");
            let rate = sheet("date,perDollar", &["2025-12-31,7"]);
            return Ok(vec![(ReportKind::ExchangeRate, rate)]);
        }
        let mut reports = company(symbol, source)?;
        for (kind, report) in &mut reports {
            let (column, value) = match kind {
                ReportKind::IncomeStatement => ("reportedCurrency", "DKK"),
                ReportKind::Eps => (crate::report::PER_LISTED_SHARE, "1"),
                _ => continue,
            };
            for table in &mut report.tables {
                table.columns.push(column.into());
                table.rows.iter_mut().for_each(|row| row.push(value.into()));
            }
        }
        Ok(reports)
    }

    /// The made-up company with cash flows: 20 a year for 10 shares, or 5 after
    /// the split.
    fn valued(symbol: &str, source: Source) -> Result<NewReports, Failure> {
        let mut reports = company(symbol, source)?;
        for (kind, report) in &mut reports {
            let new = match kind {
                ReportKind::IncomeStatement => {
                    sheet("fiscalDateEnding,totalRevenue", &["2025-12-31,100"])
                }
                ReportKind::BalanceSheet => sheet(
                    "fiscalDateEnding,totalAssets,totalCurrentAssets",
                    &["2025-12-31,9,5"],
                ),
                ReportKind::CashFlow => sheet(
                    "fiscalDateEnding,operatingCashflow,capitalExpenditures,stockBasedCompensation",
                    &["2025-12-31,40,10,10"],
                ),
                ReportKind::Shares => sheet(
                    "fiscalDateEnding,filed,sharesDiluted",
                    &["2025-12-31,2026-01-30,10"],
                ),
                _ => continue,
            };
            *report = new;
        }
        Ok(reports)
    }

    /// The fair value of today that the table shows.
    fn fair_value(t: &Test, symbol: &str) -> String {
        let key = (symbol.to_string(), ReportKind::Dcf);
        let table = t.app.symbols.reports.table(&key, Period::Annual).unwrap();
        table.rows[0][1].clone()
    }

    /// A valuation shows its inputs, and t, g and i change them. The changes
    /// are there again after a restart.
    #[test]
    fn a_valuation_with_other_inputs() {
        let dir = TempDir::new("dcf");
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        t.app
            .symbols
            .entries
            .iter_mut()
            .for_each(|e| e.saved = true);
        press(&mut t.app, KeyCode::Char('t'));
        assert!(t.app.fundamentals.form.is_none(), "nothing to value yet");
        open(&mut t, ReportKind::Dcf);
        assert_eq!(
            answer_all(&mut t, valued),
            ibm(&[Source::Sec, Source::Tiingo])
        );
        let text = render(&mut t.app, 140, 50);
        for shown in [
            "Return 9% · Growth 5% · After year 10 2.5%",
            "Cash flow 20 (last fiscal year)",
            "Fair value per share",
            "2026-02-10",
            "Annual · calculated",
        ] {
            assert!(text.contains(shown), "{shown} {text}");
        }
        let at_first = fair_value(&t, "IBM");
        // 20 a year for 20 shares today, growing by 5% and then less.
        assert_eq!(at_first, "18.17");
        assert!(dir.0.join("IBM/dcf_annual.csv").exists());

        // Letters and digits go to the form, and Enter closes it.
        press(&mut t.app, KeyCode::Char('t'));
        type_text(&mut t.app, "q12");
        press(&mut t.app, KeyCode::Enter);
        assert!(!t.app.quit);
        let text = render(&mut t.app, 140, 50);
        assert!(text.contains("Type a percentage from 3 to 30"), "{text}");
        for _ in 0..4 {
            press(&mut t.app, KeyCode::Backspace);
        }
        type_text(&mut t.app, "12");
        press(&mut t.app, KeyCode::Enter);
        assert!(t.app.fundamentals.form.is_none());
        assert!(render(&mut t.app, 140, 50).contains("Return 12%*"));
        assert_ne!(fair_value(&t, "IBM"), at_first);

        // Everything in one form, then the return for all.
        press(&mut t.app, KeyCode::Char('i'));
        press(&mut t.app, KeyCode::Down);
        type_text(&mut t.app, "0");
        for _ in 0..3 {
            press(&mut t.app, KeyCode::Down);
        }
        type_text(&mut t.app, "1.2K");
        press(&mut t.app, KeyCode::Down);
        press(&mut t.app, KeyCode::Char(' '));
        press(&mut t.app, KeyCode::Char('A'));
        let text = render(&mut t.app, 140, 50);
        for shown in [
            "Valuation of IBM",
            "12% is now the return for all stocks",
            "ignored*",
            "1,200*",
        ] {
            assert!(text.contains(shown), "{shown} {text}");
        }
        press(&mut t.app, KeyCode::Esc);
        let text = render(&mut t.app, 140, 50);
        assert!(text.contains("Growth 0%*"), "{text}");
        assert!(text.contains("Cash flow 1,200 (your own)*"), "{text}");
        let changed = fair_value(&t, "IBM");

        let mut t = setup(Some(t.app.session()), &dir.0);
        t.app.open_tab(Tab::Fundamentals);
        press(&mut t.app, KeyCode::Char('+'));
        open(&mut t, ReportKind::Dcf);
        assert_eq!(answer_all(&mut t, valued), []);
        assert_eq!(fair_value(&t, "IBM"), changed);
    }

    /// v shows values for other rates, also where there is no room for both.
    #[test]
    fn fair_values_at_other_rates() {
        let dir = TempDir::new("dcf_values");
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        open(&mut t, ReportKind::Dcf);
        answer_all(&mut t, valued);
        press(&mut t.app, KeyCode::Char('v'));
        for (width, height) in [(60, 17), (80, 24), (140, 50)] {
            let text = render(&mut t.app, width, height);
            for shown in ["8%", "10%", "1%", "9%", "18.17"] {
                assert!(text.contains(shown), "{shown} {text}");
            }
            press(&mut t.app, KeyCode::Char('i'));
            let text = render(&mut t.app, width, height);
            assert!(text.contains("Esc close"), "{text}");
            assert!(text.contains("A return for all stocks"), "{text}");
            press(&mut t.app, KeyCode::Esc);
        }
        press(&mut t.app, KeyCode::Char('v'));
        assert!(!render(&mut t.app, 140, 50).contains("growth ↓"));
        // Other reports keep their chart.
        press(&mut t.app, KeyCode::Char('v'));
        open(&mut t, ReportKind::Ratios);
        assert!(!render(&mut t.app, 140, 50).contains("growth ↓"));
    }

    /// While comparing, a change counts for all stocks, but growth is for each.
    #[test]
    fn valuations_side_by_side() {
        let dir = TempDir::new("dcf_compare");
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        t.app.symbols.entries.push(crate::symbols::Entry {
            symbol: symbol("AAPL", "Equity"),
            saved: true,
        });
        t.app.fundamentals.compared = vec!["IBM".into(), "AAPL".into()];
        open(&mut t, ReportKind::Dcf);
        press(&mut t.app, KeyCode::Char('c'));
        answer_all(&mut t, valued);
        let text = render(&mut t.app, 140, 50);
        assert!(
            text.contains("Return 9% · After year 10 2.5% · Cash flow latest"),
            "{text}"
        );
        assert_eq!(fair_value(&t, "AAPL"), "18.17");

        press(&mut t.app, KeyCode::Char('g'));
        assert!(t.app.fundamentals.form.is_none());
        press(&mut t.app, KeyCode::Char('t'));
        type_text(&mut t.app, "10");
        press(&mut t.app, KeyCode::Enter);
        assert_ne!(fair_value(&t, "AAPL"), "18.17");
        assert_eq!(fair_value(&t, "AAPL"), fair_value(&t, "IBM"));

        // A change for one of them shows as a difference.
        press(&mut t.app, KeyCode::Char('c'));
        press(&mut t.app, KeyCode::Char('t'));
        press(&mut t.app, KeyCode::Backspace);
        press(&mut t.app, KeyCode::Enter);
        press(&mut t.app, KeyCode::Char('c'));
        let text = render(&mut t.app, 140, 50);
        assert!(text.contains("Return differs*"), "{text}");
        press(&mut t.app, KeyCode::Char('i'));
        press(&mut t.app, KeyCode::Char('A'));
        assert!(render(&mut t.app, 140, 50).contains("Type one first"));
        for (width, height) in [(60, 17), (80, 24)] {
            render(&mut t.app, width, height);
        }
    }

    /// The rate is asked for once the reports show which currency it is.
    #[test]
    fn foreign_companies_need_an_exchange_rate() {
        let dir = TempDir::new("foreign");
        let price_to_earnings = "P/E ratio                                    140 "; // 7 x 80 / 4
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        open(&mut t, ReportKind::Ratios);
        let asked = answer_all(&mut t, |symbol, source| match source {
            Source::Fred => failure("no connection", false),
            _ => danish(symbol, source),
        });
        let rate = ("DKK".to_string(), Source::Fred);
        assert_eq!(asked.iter().filter(|a| **a == rate).count(), 1);
        assert_eq!(asked.len(), 3);
        let text = render(&mut t.app, 140, 60);
        assert!(text.contains("exchange rate missing"), "{text}");
        assert!(!text.contains("P/E ratio"), "{text}");

        open(&mut t, ReportKind::Ratios); // asking again gets only what lacks
        assert_eq!(answer_all(&mut t, danish), [rate]);
        let text = render(&mut t.app, 140, 60);
        assert!(text.contains(price_to_earnings), "{text}");
        assert!(!text.contains("missing"), "{text}");

        // After a restart, it is there already.
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        open(&mut t, ReportKind::Ratios);
        assert_eq!(answer_all(&mut t, danish), []);
        assert!(render(&mut t.app, 140, 60).contains(price_to_earnings));
        press(&mut t.app, KeyCode::Char('X'));
        press(&mut t.app, KeyCode::Char('y'));
        assert!(!dir.0.join("DKK").exists());
    }

    /// Margins only need the reports, so they are shown while prices are
    /// missing.
    #[test]
    fn without_prices_ratios_say_so() {
        let dir = TempDir::new("partial");
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        open(&mut t, ReportKind::Ratios);
        answer_all(&mut t, |symbol, source| match source {
            Source::Tiingo => failure("no connection", false),
            _ => company(symbol, source),
        });
        let text = render(&mut t.app, 140, 40);
        assert!(text.contains("prices missing"), "{text}");
        assert!(
            text.contains("Net margin %") && !text.contains("P/E ratio"),
            "{text}"
        );
        open(&mut t, ReportKind::Ratios); // asking again gets only what lacks
        assert_eq!(answer_all(&mut t, company), ibm(&[Source::Tiingo]));
        assert!(render(&mut t.app, 140, 60).contains("P/E ratio"));
    }

    /// A later success of another source must not hide why a report is missing.
    #[test]
    fn reasons_for_missing_reports_stay_visible() {
        let dir = TempDir::new("reasons");
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        open(&mut t, ReportKind::Eps);
        answer_all(&mut t, |symbol, source| match source {
            Source::Sec => failure("the SEC has no data", false),
            _ => company(symbol, source),
        });
        assert!(t.app.shared.status.starts_with("Loaded IBM prices"));
        assert!(render(&mut t.app, 140, 40).contains("the SEC has no data"));
    }

    /// Asking again is pointless until the limit is lifted, unless the user
    /// wants to.
    #[test]
    fn a_limit_stops_the_rest_of_the_queue() {
        let dir = TempDir::new("limit");
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        for id in ["AAPL", "MSFT"] {
            t.app.symbols.entries.push(crate::symbols::Entry {
                symbol: symbol(id, "Equity"),
                saved: true,
            });
        }
        t.app.fundamentals.compared = vec!["IBM".into(), "AAPL".into(), "MSFT".into()];
        open(&mut t, KIND);
        assert_eq!(answer_all(&mut t, company).len(), 1);
        open(&mut t, ReportKind::Dividends);
        press(&mut t.app, KeyCode::Char('c'));
        let limited = |_: &str, _| failure("limit reached", true);
        assert_eq!(answer_all(&mut t, limited).len(), 1);
        assert!(t.app.shared.status.contains("limit reached"));
        press(&mut t.app, KeyCode::Char('r')); // tries all again
        assert_eq!(answer_all(&mut t, company).len(), 3);
    }

    /// The files keep the original figures, as later splits change the adjusted
    /// ones.
    #[test]
    fn dividends_are_shown_in_todays_shares_but_saved_as_received() {
        let dir = TempDir::new("dividends");
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        open(&mut t, ReportKind::Dividends);
        assert_eq!(answer_all(&mut t, company), ibm(&[Source::Tiingo]));
        let text = render(&mut t.app, 140, 40);
        assert!(
            text.contains("Dividends · split-adjusted") && text.contains("1.5"),
            "{text}"
        );
        let csv = std::fs::read_to_string(dir.0.join("IBM/dividends.csv")).unwrap();
        assert!(csv.contains("2025-06-01,3\n"), "{csv}");
    }

    /// Picks stocks, compares two reports, and takes stocks out and in again.
    #[test]
    fn stocks_are_compared_and_toggled() {
        let dir = TempDir::new("compare");
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        press(&mut t.app, KeyCode::Char('c'));
        assert!(t.app.shared.status.starts_with("Pick stocks"));
        press(&mut t.app, KeyCode::Up);
        press(&mut t.app, KeyCode::Char(' '));
        assert!(t.app.shared.status.contains("cannot be compared")); // QQQ, a fund
        for id in ["AAPL", "MSFT"] {
            t.app.symbols.entries.push(crate::symbols::Entry {
                symbol: symbol(id, "Equity"),
                saved: true,
            });
        }
        press(&mut t.app, KeyCode::Down);
        press(&mut t.app, KeyCode::Char(' ')); // IBM
        for _ in 0..=ReportKind::LISTED.len() {
            press(&mut t.app, KeyCode::Down);
        }
        press(&mut t.app, KeyCode::Char(' ')); // AAPL
        assert_eq!(t.app.fundamentals.compared, ["IBM", "AAPL"]);
        open(&mut t, KIND);
        press(&mut t.app, KeyCode::Char('c'));
        assert!(render(&mut t.app, 140, 50).contains("loading"));
        assert_eq!(answer_all(&mut t, company).len(), 2);

        // Pointing at a stock, or at one of its reports, makes it stand out.
        let colors = [
            Color::LightCyan,
            Color::LightYellow,
            Color::Rgb(40, 95, 95),
            Color::Rgb(95, 90, 40),
        ];
        for row in ["AAPL", "IBM", "Balance sheet"] {
            point_at(&mut t.app, row);
            let shown = count_colors(&mut t.app, colors).map(|count| count > 0);
            let ibm = row != "AAPL";
            assert_eq!(shown, [ibm, !ibm, !ibm, ibm], "{row}");
        }
        mouse(&mut t.app, MouseEventKind::Moved, 0, 0);

        let text = render(&mut t.app, 140, 50);
        assert!(
            text.contains("Compare · Income statement · Annual"),
            "{text}"
        );
        assert!(text.contains("Indexed (Dec 2024 = 100)"), "{text}");
        assert!(
            text.contains("67,000,000,000") || text.contains("67.00B"),
            "{text}"
        );
        let plotted = |t: &Test| {
            t.app
                .fundamentals
                .plot
                .series
                .iter()
                .map(|p| p.meta.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(plotted(&t), ["IBM", "AAPL"]);

        // Ratios have their own scaling, as they are comparable already.
        open(&mut t, ReportKind::Ratios);
        answer_all(&mut t, company);
        assert!(!render(&mut t.app, 140, 50).contains("Indexed ("));
        open(&mut t, KIND);
        assert!(render(&mut t.app, 140, 50).contains("Indexed ("));

        // Out and in again, without another download.
        t.app.fundamentals.focus = Focus::List;
        press(&mut t.app, KeyCode::Char(' ')); // IBM, whose report was open
        render(&mut t.app, 140, 50);
        assert_eq!(plotted(&t), ["AAPL"]);
        press(&mut t.app, KeyCode::Char(' '));
        render(&mut t.app, 140, 50);
        assert_eq!(plotted(&t), ["AAPL", "IBM"]);
        assert_eq!(answer_all(&mut t, company), []);

        // Removing the open one goes on with the rest; only saved ones return.
        press(&mut t.app, KeyCode::Char('d'));
        assert!(t.app.fundamentals.comparing);
        assert_eq!(t.app.session().compared, ["AAPL"]);
        for (width, height) in [(20, 5), (60, 15), (80, 24)] {
            render(&mut t.app, width, height);
        }
    }
}

/// What the sources say about a made-up fund with two stocks, or with bonds if
/// its name says so.
fn fund(symbol: &str, source: Source) -> Result<NewReports, Failure> {
    let is_bond_fund = symbol.starts_with('B');
    let mut facts = vec![
        "name,Test Fund,",
        "expense_ratio_pct,0.03,Prospectus of 2026-04-28",
        "net_assets,1729778525533,Holdings of 2026-09-30",
        "holdings_count,2,Holdings of 2026-09-30",
    ];
    if is_bond_fund {
        facts.push("duration_years,5.55,Holdings of 2026-09-30");
        facts.push("average_maturity_years,8.1,Holdings of 2026-09-30");
    }
    let bonds = [
        "US TREASURY N/B,,99,5000000,Bonds,4.25,2034-11-15,US",
        "CASH FUND,,1,50000,Cash and money market funds,,,US",
    ];
    let stocks = [
        "Apple Inc,AAPL,60,3000000,Common stocks,,,US",
        "Nike Inc,NKE,40,2000000,Common stocks,,,US",
    ];
    let single = |mut report: Report| {
        report.tables.truncate(1);
        report
    };
    let report = |kind| match kind {
        ReportKind::EtfFacts => sheet("field,value,source", &facts),
        ReportKind::EtfBreakdown => sheet(
            "group,name,percent",
            &[
                "Asset type,Common stocks,99.5",
                "Asset type,Cash,0.5",
                "Country,US,100",
            ],
        ),
        ReportKind::EtfHoldings => sheet(
            "name,ticker,percent,value,type,coupon_pct,maturity,country",
            if is_bond_fund { &bonds } else { &stocks },
        ),
        ReportKind::Prices => sheet("date,close", &["2026-12-21,200", "2020-01-02,100"]),
        ReportKind::Dividends => sheet(
            "ex_dividend_date,amount",
            &[
                "2026-12-21,1",
                "2026-09-21,1",
                "2026-06-22,1",
                "2026-03-23,1",
                "2025-12-22,1",
            ],
        ),
        _ => sheet("effective_date,split_factor", &["2010-02-10,2"]),
    };
    let kinds = source.reports().iter();
    Ok(kinds.map(|&kind| (kind, single(report(kind)))).collect())
}

mod etfs_tab {
    use super::*;

    /// Text with gaps goes to the SEC's lists, and to Tiingo if they have
    /// nothing. A single word goes to Tiingo at once.
    #[test]
    fn searches_with_gaps() {
        let search = |t: &mut Test, text: &str| {
            t.app.open_tab(Tab::Etfs);
            t.app.etfs.focus = Focus::Search;
            t.app.symbols.search.query.clear();
            type_text(&mut t.app, text);
            press(&mut t.app, KeyCode::Enter);
        };
        let sent = |requests: &Receiver<api::Request>| match requests.try_recv() {
            Ok(api::Request::Search { id, text }) => Some((id, text)),
            _ => None,
        };
        let mut t = setup(None, Path::new("unused"));
        search(&mut t, "bnd");
        assert_eq!(sent(&t.tiingo).unwrap().1, "bnd");
        assert!(sent(&t.names).is_none());
        t.app.on_stock_data(api::Response::Search {
            source: Source::Tiingo,
            id: 1,
            result: Ok(Vec::new()),
        });

        for text in ["vanguard*bond", "vanguard bond"] {
            search(&mut t, text);
            let (id, asked) = sent(&t.names).unwrap();
            assert_eq!(asked, text);
            assert!(sent(&t.tiingo).is_none());
            t.app.on_stock_data(api::Response::Search {
                source: Source::SecNames,
                id,
                result: Ok(vec![symbol("BND", "ETF")]),
            });
            assert_eq!(t.app.symbols.results[0].id, "BND");
        }

        let nothing = Failure {
            message: "no internet".into(),
            limited: false,
        };
        for result in [Ok(Vec::new()), Err(nothing)] {
            search(&mut t, "some*thing");
            let (id, _) = sent(&t.names).unwrap();
            t.app.on_stock_data(api::Response::Search {
                source: Source::SecNames,
                id,
                result,
            });
            assert_eq!(sent(&t.tiingo).unwrap(), (id, "some*thing".to_string()));
            t.app.on_stock_data(api::Response::Search {
                source: Source::Tiingo,
                id,
                result: Ok(Vec::new()),
            });
            assert!(t.app.shared.status.contains("No symbols found"));
        }
    }

    /// An app on this tab with the fund QQQ open. The company IBM is there too.
    fn with_fund(dir: &Path) -> Test {
        let mut t = symbols_open(Tab::Stocks, dir);
        t.app.open_tab(Tab::Etfs);
        t.app.etfs.focus = Focus::List;
        press(&mut t.app, KeyCode::Down);
        press(&mut t.app, KeyCode::Enter);
        t
    }

    /// Opening a fund asks for its filings, and for prices to get the yield.
    #[test]
    fn a_fund_with_its_costs_yield_and_holdings() {
        let dir = TempDir::new("etf");
        let mut t = with_fund(&dir.0);
        let text = render(&mut t.app, 120, 40);
        assert!(text.contains("Reading the fund's filings"), "{text}");
        let (_, funds) = text.split_once("┌ Funds").unwrap();
        assert!(!funds.contains("IBM"), "only funds are listed: {text}");
        let asked = answer_all(&mut t, fund);
        assert!(asked.contains(&("QQQ".into(), Source::SecEtf)), "{asked:?}");
        assert!(asked.contains(&("QQQ".into(), Source::Tiingo)), "{asked:?}");

        let text = render(&mut t.app, 120, 40);
        for part in [
            "QQQ · Test Fund",
            "0.03%",
            "2%",
            "$1.73T",
            "What the fund costs",
        ] {
            assert!(text.contains(part), "{part} {text}");
        }
        // The selected fact is explained, also when it is not known.
        press(&mut t.app, KeyCode::Down);
        let text = render(&mut t.app, 120, 40);
        assert!(text.contains("4 payments in a year"), "{text}");
        press(&mut t.app, KeyCode::Down);
        let text = render(&mut t.app, 120, 40);
        assert!(text.contains("Only funds with many bonds"), "{text}");

        click(&mut t.app, "2 Breakdown");
        let text = render(&mut t.app, 120, 40);
        assert!(
            text.contains("Asset type") && text.contains("99.50%"),
            "{text}"
        );
        press(&mut t.app, KeyCode::Char('3'));
        let text = render(&mut t.app, 120, 40);
        assert!(
            text.contains("Apple Inc") && text.contains("60.00"),
            "{text}"
        );

        // The files are good for a week, and only the prices for a day.
        for kind in Source::SecEtf.reports() {
            age_file(&dir.0.join("QQQ").join(kind.files()[0]), 3);
        }
        let mut again = with_fund(&dir.0);
        assert_eq!(answer_all(&mut again, fund), []);
        assert!(render(&mut again.app, 120, 40).contains("$1.73T"));
        for kind in Source::SecEtf.reports() {
            age_file(&dir.0.join("QQQ").join(kind.files()[0]), 8);
        }
        let mut later = with_fund(&dir.0);
        assert_eq!(
            answer_all(&mut later, fund),
            [("QQQ".to_string(), Source::SecEtf)]
        );
    }

    /// Bonds have a coupon and a maturity in place of a ticker.
    #[test]
    fn a_bond_fund() {
        let dir = TempDir::new("bonds");
        let mut t = setup(None, &dir.0);
        t.app.symbols.load(vec![symbol("BND", "ETF")], |_| true);
        t.app.open_tab(Tab::Etfs);
        t.app.etfs.restore(&t.app.symbols);
        press(&mut t.app, KeyCode::Enter);
        answer_all(&mut t, fund);
        assert!(render(&mut t.app, 120, 40).contains("5.55 years"));
        press(&mut t.app, KeyCode::Char('3'));
        let text = render(&mut t.app, 120, 40);
        assert!(
            text.contains("4.25") && text.contains("2034-11-15"),
            "{text}"
        );
        press(&mut t.app, KeyCode::Char('S'));
        assert!(t.app.lists.form.is_none(), "bonds cannot be plotted");
    }

    /// Letters go into the filter, and Esc shows everything again.
    #[test]
    fn filter_and_save_holdings() {
        let dir = TempDir::new("etf-filter");
        let mut t = with_fund(&dir.0);
        answer_all(&mut t, fund);
        press(&mut t.app, KeyCode::Char('3'));
        type_text(&mut t.app, "fnike");
        let text = render(&mut t.app, 120, 40);
        assert!(
            text.contains("Nike Inc") && !text.contains("Apple Inc"),
            "{text}"
        );
        type_text(&mut t.app, "q");
        assert!(!t.app.quit);
        press(&mut t.app, KeyCode::Esc);
        assert!(render(&mut t.app, 120, 40).contains("Apple Inc"));

        // The list is for the Stocks tab, and does not change what is there.
        press(&mut t.app, KeyCode::Char('S'));
        assert!(render(&mut t.app, 120, 40).contains("QQQ holdings"));
        press(&mut t.app, KeyCode::Enter);
        let list = t.app.lists.library.find("QQQ holdings").unwrap();
        let ids: Vec<_> = list.items().iter().map(|i| i.id.to_string()).collect();
        assert_eq!(ids, ["AAPL", "NKE"]);
        assert_eq!(t.app.symbols.entries.len(), 2);
        assert!(t.app.lists.loaded(Kind::Stocks).is_none());
    }

    /// Enter in the holdings of a fund does the same, but only on that page.
    #[test]
    fn pick_a_holding_of_a_fund() {
        let dir = TempDir::new("etf-pick");
        let mut t = with_fund(&dir.0);
        answer_all(&mut t, fund);
        press(&mut t.app, KeyCode::Enter); // picks nothing in the overview
        assert_eq!(t.app.symbols.entries.len(), 2);
        press(&mut t.app, KeyCode::Char('3'));
        press(&mut t.app, KeyCode::Enter);
        assert_eq!(t.app.symbols.entries.last().unwrap().symbol.id, "AAPL");
        assert!(render(&mut t.app, 120, 40).contains("● Apple Inc"));
        assert_eq!(t.app.etfs.open.as_deref(), Some("QQQ"));
        press(&mut t.app, KeyCode::Enter);
        assert_eq!(t.app.symbols.entries.len(), 2);
    }

    /// `D` removes the funds from all tabs after a question. The company and
    /// the files stay.
    #[test]
    fn clearing_removes_only_funds() {
        let dir = TempDir::new("etf-clear");
        let mut t = with_fund(&dir.0);
        answer_all(&mut t, fund);
        press(&mut t.app, KeyCode::Char('D'));
        let text = render(&mut t.app, 80, 24);
        assert!(text.contains("Clear the unsaved 1 fund from ETFs and Stocks? y = yes"));
        press(&mut t.app, KeyCode::Char('n'));
        assert_eq!(t.app.symbols.entries.len(), 2);

        press(&mut t.app, KeyCode::Char('D'));
        press(&mut t.app, KeyCode::Char('y'));
        let left: Vec<_> = t
            .app
            .symbols
            .entries
            .iter()
            .map(|e| &*e.symbol.id)
            .collect();
        assert_eq!(left, ["IBM"]);
        assert!(t.app.etfs.open.is_none());
        assert!(dir.0.join("QQQ/etf_holdings.csv").exists());
        render(&mut t.app, 80, 24);
        press(&mut t.app, KeyCode::Char('D'));
        assert!(!t.app.lists.is_asking(), "there is nothing to lose");
    }

    /// `S` on the left saves the funds. Loading them again leaves companies
    /// alone, and is offered as an overwrite the next time.
    #[test]
    fn save_and_load_a_list_of_funds() {
        let dir = TempDir::new("etf-lists");
        let mut t = with_fund(&dir.0);
        answer_all(&mut t, fund);
        press(&mut t.app, KeyCode::Esc);
        press(&mut t.app, KeyCode::Char('S'));
        assert!(render(&mut t.app, 120, 40).contains("Save what is in ETFs as a list"));
        type_text(&mut t.app, "My funds");
        assert!(render(&mut t.app, 120, 40).contains("Saves a new list of 1 fund"));
        press(&mut t.app, KeyCode::Enter);
        assert_eq!(t.app.session().symbols.len(), 1, "saved funds are kept");
        assert!(render(&mut t.app, 120, 40).contains("List: My funds"));

        // It is in a list now, so there is no question.
        press(&mut t.app, KeyCode::Char('D'));
        assert!(!t.app.lists.is_asking());
        assert_eq!(t.app.symbols.entries.len(), 1);
        t.app.symbols.entries.push(crate::symbols::Entry {
            symbol: symbol("BND", "ETF"),
            saved: false,
        });

        t.app.open_tab(Tab::Lists);
        let text = render(&mut t.app, 120, 40);
        assert!(text.contains("My funds  ETFs, yours"), "{text}");
        assert!(
            text.contains(" 1 fund ") && !text.contains("not plotted"),
            "{text}"
        );
        press(&mut t.app, KeyCode::Enter);
        assert!(render(&mut t.app, 120, 40).contains("Replace the unsaved 1 fund in ETFs?"));
        press(&mut t.app, KeyCode::Char('a'));
        assert_eq!(t.app.tab, Tab::Etfs);
        let ids = |t: &Test| -> Vec<String> {
            let entries = t.app.symbols.entries.iter();
            entries.map(|e| e.symbol.id.clone()).collect()
        };
        assert_eq!(ids(&t), ["IBM", "BND", "QQQ"]);

        t.app.open_tab(Tab::Lists);
        press(&mut t.app, KeyCode::Enter);
        press(&mut t.app, KeyCode::Char('y'));
        assert_eq!(ids(&t), ["IBM", "QQQ"], "companies stay");
        press(&mut t.app, KeyCode::Enter); // opens the fund from its files
        assert_eq!(t.app.etfs.open.as_deref(), Some("QQQ"));
        press(&mut t.app, KeyCode::Esc);
        press(&mut t.app, KeyCode::Char('S'));
        assert!(render(&mut t.app, 120, 40).contains("Overwrites this list: 1 fund -> 1 fund"));
    }

    /// Companies are not funds, trusts without a report say why, and removing a
    /// fund closes it.
    #[test]
    fn what_is_not_there() {
        let dir = TempDir::new("etf-missing");
        let mut t = with_fund(&dir.0);
        answer_all(&mut t, |_, source| match source {
            Source::SecEtf => failure("the SEC has no portfolio report for QQQ", false),
            source => fund("QQQ", source),
        });
        let text = render(&mut t.app, 120, 40);
        assert!(text.contains("no portfolio report"), "{text}");
        t.app.etfs.focus = Focus::Results;
        t.app.symbols.results_state.select(Some(1));
        press(&mut t.app, KeyCode::Enter);
        assert!(t.app.shared.status.contains("IBM is a company"));
        t.app.etfs.focus = Focus::List;
        press(&mut t.app, KeyCode::Char('d'));
        assert!(t.app.etfs.open.is_none());
        assert_eq!(t.app.symbols.entries.len(), 1);
    }
}

mod firms_tab {
    use super::*;

    /// A made-up 13F report.
    fn report(_: &str, _: Source) -> Result<NewReports, Failure> {
        let facts = [
            "name,BIG FUND LLC",
            "report_date,2026-09-30",
            "filed,2026-11-14",
            "total_value,2000000000",
            "previous_total_value,1000000000",
            "positions,3",
            "new_positions,1",
            "sold_positions,1",
            "top_ten_pct,100",
        ];
        let holdings = [
            "APPLE INC,AAPL,50,1000000000,4000000,-5.7,Shares,COM,Equity",
            "APPLE INC,AAPL,30,600000000,2000000,new,Put,COM,Equity",
            "SPDR S&P 500,SPY,20,400000000,600000,0,Shares,TR UNIT,ETF",
            "NIKE INC,NKE,0,0,0,sold,Shares,CL B,Equity",
        ];
        let columns = "name,ticker,percent,value,shares,change,type,class,security";
        let mut reports = vec![
            (ReportKind::FirmFacts, sheet("field,value", &facts)),
            (ReportKind::FirmHoldings, sheet(columns, &holdings)),
        ];
        for (_, report) in &mut reports {
            report.tables.truncate(1);
        }
        Ok(reports)
    }

    /// Searches, and answers with a firm of that name and one that holds it.
    fn search(t: &mut Test) {
        t.app.open_tab(Tab::Firms);
        t.app.firms.focus = Focus::Search;
        type_text(&mut t.app, "aapl");
        press(&mut t.app, KeyCode::Enter);
        let Ok(api::Request::Search { id, text }) = t.firms.try_recv() else {
            panic!()
        };
        assert_eq!(text, "aapl");
        t.app.on_stock_data(api::Response::Search {
            source: Source::Sec13f,
            id,
            result: Ok(vec![symbol("CIK1", "Name"), symbol("CIK2", "Holder")]),
        });
    }

    /// Everything on one firm, and the filter for the one found by a holding.
    #[test]
    fn find_firms_by_name_and_by_holding() {
        let dir = TempDir::new("firms");
        let mut t = setup(None, &dir.0);
        search(&mut t);
        assert!(t.app.symbols.results.is_empty(), "not the search of Stocks");
        assert!(
            t.app
                .shared
                .status
                .starts_with("1 firms by name, 1 by what")
        );
        press(&mut t.app, KeyCode::Enter);
        assert_eq!(
            answer_all(&mut t, report),
            [("CIK1".to_string(), Source::Sec13f)]
        );
        let text = render(&mut t.app, 140, 40);
        // The message has the name of the firm, and not its number.
        assert!(t.app.shared.status.contains("CIK1 Company 13F"));
        for part in [
            "$2.00B (+100.0% in a quarter)",
            "1 new, 1 sold",
            "-5.7%",
            "NIKE",
        ] {
            assert!(text.contains(part), "{part} {text}");
        }

        t.app.firms.focus = Focus::Results;
        press(&mut t.app, KeyCode::Down);
        press(&mut t.app, KeyCode::Enter);
        answer_all(&mut t, report);
        let text = render(&mut t.app, 140, 40);
        assert!(text.contains("Filter: aapl  2 of 4"), "{text}");
        assert!(!text.contains("NIKE"), "{text}");
        press(&mut t.app, KeyCode::Esc);
        assert!(render(&mut t.app, 140, 40).contains("NIKE"));
        press(&mut t.app, KeyCode::Esc);
        assert_eq!(t.app.firms.focus, Focus::List);
    }

    /// Kept firms return in the next run, with their holdings from the files.
    #[test]
    fn keep_a_firm_and_save_its_holdings() {
        let dir = TempDir::new("firms-kept");
        let mut t = setup(None, &dir.0);
        search(&mut t);
        press(&mut t.app, KeyCode::Enter);
        answer_all(&mut t, report);
        t.app.firms.focus = Focus::List;
        assert!(t.app.session().firms.is_empty());
        press(&mut t.app, KeyCode::Char('w'));
        assert_eq!(t.app.session().firms.len(), 1);

        t.app.firms.focus = Focus::Table; // on the left, S saves the firms
        press(&mut t.app, KeyCode::Char('S'));
        press(&mut t.app, KeyCode::Enter);
        let list = t.app.lists.library.find("CIK1 Company").unwrap();
        let ids: Vec<_> = list.items().iter().map(|i| i.id.to_string()).collect();
        assert_eq!(ids, ["AAPL", "SPY"], "no options and nothing sold");
        assert!(list.description.contains("2026-09-30"));

        let mut next = setup(Some(t.app.session()), &dir.0);
        next.app.open_tab(Tab::Firms);
        press(&mut next.app, KeyCode::Enter);
        assert_eq!(answer_all(&mut next, report), []);
        assert!(render(&mut next.app, 140, 40).contains("APPLE INC"));
        press(&mut next.app, KeyCode::Esc);
        press(&mut next.app, KeyCode::Char('d'));
        assert!(next.app.firms.open.is_none());
        assert!(render(&mut next.app, 140, 40).contains("Search for a firm"));
    }

    /// Enter adds a single holding to Symbols, marks it, and takes it out again.
    #[test]
    fn pick_single_holdings() {
        let dir = TempDir::new("firms-pick");
        let mut t = setup(None, &dir.0);
        search(&mut t);
        press(&mut t.app, KeyCode::Enter);
        press(&mut t.app, KeyCode::Enter); // nothing to pick yet
        assert!(t.app.symbols.entries.is_empty());
        answer_all(&mut t, report);

        let ids = |t: &Test| -> Vec<String> {
            let kept = t.app.session().symbols.into_iter();
            kept.map(|s| format!("{} {}", s.id, s.kind)).collect()
        };
        press(&mut t.app, KeyCode::Enter); // Apple
        assert_eq!(
            t.app.shared.status,
            "Added AAPL to Stocks and Fundamentals. Enter again removes it"
        );
        press(&mut t.app, KeyCode::Down);
        press(&mut t.app, KeyCode::Down);
        press(&mut t.app, KeyCode::Char(' ')); // a fund
        assert!(
            t.app
                .shared
                .status
                .starts_with("Added SPY to Stocks and ETFs")
        );
        assert_eq!(ids(&t), ["AAPL Equity", "SPY ETF"]);
        let text = render(&mut t.app, 140, 40);
        assert_eq!(text.matches("● APPLE INC").count(), 2, "also the option");
        assert!(text.contains("● SPDR") && text.contains("  NIKE"), "{text}");

        // The option stands for the same stock.
        press(&mut t.app, KeyCode::Up);
        press(&mut t.app, KeyCode::Enter);
        assert_eq!(ids(&t), ["SPY ETF"]);
        assert!(!render(&mut t.app, 140, 40).contains("● APPLE"));

        // It is there to plot, but nothing is downloaded before that.
        t.app.open_tab(Tab::Stocks);
        assert!(render(&mut t.app, 140, 40).contains("SPY"));
        assert_eq!(answer_all(&mut t, report), []);
    }

    /// `S` on the left saves the firms, and loading brings them back.
    #[test]
    fn save_and_load_a_list_of_firms() {
        let dir = TempDir::new("firms-lists");
        let mut t = setup(None, &dir.0);
        search(&mut t);
        press(&mut t.app, KeyCode::Char('w'));
        press(&mut t.app, KeyCode::Down);
        press(&mut t.app, KeyCode::Enter);
        answer_all(&mut t, report);
        t.app.firms.focus = Focus::List;
        press(&mut t.app, KeyCode::Char('S'));
        assert!(render(&mut t.app, 120, 40).contains("Save what is in 13F as a list"));
        type_text(&mut t.app, "Big firms");
        press(&mut t.app, KeyCode::Enter);
        assert!(t.app.shared.status.contains("with 2 firms"));
        assert_eq!(t.app.session().firms.len(), 2, "both are kept now");
        press(&mut t.app, KeyCode::Char('D'));
        assert!(t.app.firms.entries.is_empty() && !t.app.lists.is_asking());

        t.app.open_tab(Tab::Lists);
        assert!(render(&mut t.app, 120, 40).contains("Big firms  13F, yours"));
        press(&mut t.app, KeyCode::Enter);
        assert_eq!(t.app.tab, Tab::Firms);
        assert_eq!(t.app.firms.entries.len(), 2);
        assert_eq!(answer_all(&mut t, report), [], "loading downloads nothing");
        assert!(render(&mut t.app, 120, 40).contains("List: Big firms"));

        // The next run knows which list it was.
        let next = setup(Some(t.app.session()), &dir.0);
        assert_eq!(next.app.firms.entries.len(), 2);
        let json = serde_json::to_string(&t.app.session()).unwrap();
        assert!(json.contains("Big firms"));
    }

    /// `D` removes all firms after a question, also while one is loading.
    #[test]
    fn clearing_removes_all_firms() {
        let dir = TempDir::new("firms-clear");
        let mut t = setup(None, &dir.0);
        search(&mut t);
        press(&mut t.app, KeyCode::Char('w'));
        press(&mut t.app, KeyCode::Down);
        press(&mut t.app, KeyCode::Enter); // starts to load
        t.app.firms.focus = Focus::List;
        press(&mut t.app, KeyCode::Char('D'));
        assert!(render(&mut t.app, 80, 24).contains("Clear the unsaved 2 firms from 13F?"));
        press(&mut t.app, KeyCode::Char('y'));
        assert!(t.app.firms.entries.is_empty() && t.app.firms.open.is_none());
        assert!(t.app.session().firms.is_empty());
        answer_all(&mut t, report); // the answer comes too late
        assert!(render(&mut t.app, 140, 40).contains("Search for a firm"));
    }

    /// The table only draws the rows in view, but reaches the last one.
    #[test]
    fn thousands_of_holdings() {
        let dir = TempDir::new("firms-large");
        let mut t = setup(None, &dir.0);
        search(&mut t);
        press(&mut t.app, KeyCode::Enter);
        answer_all(&mut t, |symbol, source| {
            let mut reports = report(symbol, source)?;
            let rows = &mut reports[1].1.tables[0].rows;
            let row = rows[0].clone();
            rows.resize(20_000, row);
            rows[19_999][0] = "THE LAST ONE".into();
            Ok(reports)
        });
        for (width, height) in [(60, 17), (80, 24), (200, 60)] {
            assert!(!render(&mut t.app, width, height).contains("THE LAST ONE"));
            press(&mut t.app, KeyCode::End);
            assert!(render(&mut t.app, width, height).contains("THE LAST ONE"));
            press(&mut t.app, KeyCode::Up);
            press(&mut t.app, KeyCode::Home);
        }
        mouse(&mut t.app, MouseEventKind::ScrollDown, 150, 30);
        render(&mut t.app, 200, 60);
        assert_eq!(t.app.firms.holdings.state.selected(), Some(1));
    }

    /// The key hints must not be cut off at 80 columns.
    #[test]
    fn hints_fit_a_small_terminal() {
        let mut firms = crate::tabs::firms::Firms::default();
        let mut etfs = crate::tabs::etfs::Etfs::default();
        for page in crate::tabs::etfs::Page::ALL {
            etfs.page = page;
            for focus in [Focus::Search, Focus::Results, Focus::List, Focus::Table] {
                (firms.focus, etfs.focus) = (focus, focus);
                for hint in [ui::firms::hints(&firms), ui::etfs::hints(&etfs)] {
                    assert!(hint.chars().count() <= 80, "{hint}");
                }
            }
        }
    }
}
