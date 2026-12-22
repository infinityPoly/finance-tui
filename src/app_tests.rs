//! Tests of whole tabs: keys, clicks and what ends up on screen.

use std::{
    path::Path,
    sync::mpsc::{Receiver, channel},
};

use ratatui::{Terminal, backend::TestBackend};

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

struct Test {
    app: App,
    fred: Receiver<Request>,
    sec: Receiver<api::Request>,
    tiingo: Receiver<api::Request>,
}

fn setup(session: Option<Session>, reports_dir: &Path) -> Test {
    let (fred_tx, fred) = channel();
    let (sec_tx, sec) = channel();
    let (tiingo_tx, tiingo) = channel();
    let app = App::new(Setup {
        fred: fred_tx,
        stocks: Senders {
            sec: Some(sec_tx),
            tiingo: Some(tiingo_tx),
        },
        today: chrono::Local::now().date_naive(),
        session,
        reports_dir: reports_dir.into(),
    });
    Test {
        app,
        fred,
        sec,
        tiingo,
    }
}

fn meta(id: &str, units: &str) -> SeriesMeta {
    SeriesMeta {
        id: id.into(),
        title: format!("{id} title"),
        units: units.into(),
        units_short: units.into(),
        frequency_short: "M".into(),
    }
}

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
        id,
        result: Ok(found),
    });
    press(&mut t.app, KeyCode::Enter); // QQQ
    press(&mut t.app, KeyCode::BackTab);
    press(&mut t.app, KeyCode::Down);
    press(&mut t.app, KeyCode::Enter); // IBM
    t
}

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

fn press(app: &mut App, code: KeyCode) {
    app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, KeyCode::Char(c));
    }
}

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

const A: (&str, &str, &[f64]) = ("AAA", "Percent", &[4.0, 6.0, 5.0, 8.0, 7.0]);
const B: (&str, &str, &[f64]) = ("BBB", "Dollars", &[1000.0, 1200.0, 1500.0, 1400.0, 2000.0]);

mod fred_tab {
    use super::*;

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

    #[test]
    fn overlay_names_the_scaling() {
        let mut t = fred_with(&[A, B]);
        assert!(render(&mut t.app, 120, 30).contains("Indexed (Jan 2020 = 100)"));
        t.app.fred.plot.series[1].visible = false;
        let text = render(&mut t.app, 120, 30);
        assert!(text.contains("10Y · Percent"));
        assert!(text.contains("BBB hidden"));
    }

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
    }
    let mut t = fred_with(&[]);
    assert!(render(&mut t.app, 100, 30).contains("Search for a series"));
}

#[test]
fn switching_tabs() {
    let mut t = fred_with(&[]);
    press(&mut t.app, KeyCode::F(2)); // works while typing too
    assert_eq!(t.app.tab, Tab::Stocks);
    press(&mut t.app, KeyCode::Esc);
    press(&mut t.app, KeyCode::Char(']'));
    assert_eq!(t.app.tab, Tab::Fundamentals);
    click(&mut t.app, "F1 FRED");
    assert_eq!(t.app.tab, Tab::Fred);
}

#[test]
fn without_a_key_the_new_tabs_only_explain() {
    let (fred, _rx) = channel();
    let mut app = App::new(Setup {
        fred,
        stocks: Senders::default(),
        today: "2024-06-01".parse().unwrap(),
        session: None,
        reports_dir: "unused".into(),
    });
    for tab in [Tab::Stocks, Tab::Fundamentals] {
        app.open_tab(tab);
        let text = render(&mut app, 120, 30);
        assert!(text.contains("TIINGO_KEY"), "{text}");
    }
}

mod stocks_tab {
    use super::*;

    fn data(t: &Test) -> &Data {
        &t.app.stocks.plot.get("IBM").unwrap().data
    }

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
        assert!(matches!(data(&t), Data::Ready(points) if points.len() == 3));
        assert_eq!(answer_all(&mut t, company), []);
        press(&mut t.app, KeyCode::Char('r')); // unless asked for new ones
        assert_eq!(answer_all(&mut t, company), ibm(&[Source::Tiingo]));
    }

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

    #[test]
    fn only_saved_symbols_are_remembered() {
        let mut t = symbols_open(Tab::Stocks, Path::new("unused"));
        press(&mut t.app, KeyCode::Enter); // plot IBM
        press(&mut t.app, KeyCode::Char('w')); // save IBM, but not QQQ
        let mut t = setup(Some(t.app.session()), Path::new("unused"));
        assert_eq!(t.app.tab, Tab::Stocks);
        assert_eq!(t.app.symbols.saved(), [symbol("IBM", "Equity")]);
        // Plotted stocks are kept up to date without asking.
        let offline = |_: &str, _| failure("no connection", false);
        assert_eq!(answer_all(&mut t, offline), ibm(&[Source::Tiingo]));
    }

    #[test]
    fn removing_a_symbol_clears_it_everywhere() {
        let dir = TempDir::new("remove");
        let mut t = symbols_open(Tab::Stocks, &dir.0);
        press(&mut t.app, KeyCode::Enter);
        press(&mut t.app, KeyCode::F(3));
        press(&mut t.app, KeyCode::Esc);
        press(&mut t.app, KeyCode::Tab);
        press(&mut t.app, KeyCode::Down);
        press(&mut t.app, KeyCode::Down);
        press(&mut t.app, KeyCode::Char('d'));
        assert_eq!(t.app.symbols.entries.len(), 1);
        press(&mut t.app, KeyCode::F(2));
        assert!(t.app.stocks.plot.series.is_empty());
        assert_eq!(t.app.stocks.list_state.selected(), Some(0));
    }
}

mod fundamentals_tab {
    use super::*;

    const KIND: ReportKind = ReportKind::IncomeStatement;

    /// Opens IBM's income statement from the list.
    fn open_report(t: &mut Test) {
        press(&mut t.app, KeyCode::Down);
        press(&mut t.app, KeyCode::Enter);
    }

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
