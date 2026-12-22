//! Tests of whole tabs: keys, clicks and what ends up on screen.

use std::{
    path::Path,
    sync::mpsc::{Receiver, channel},
};

use alpha_vantage::{Interval, Quote, Request as AvRequest, Response as AvResponse, Symbol};
use ratatui::{Terminal, backend::TestBackend};

use super::*;
use crate::{
    api::fred::{Request, Response, SeriesMeta},
    plot::{Data, View},
    report::{Period, Report, ReportKind},
    series::{Point, Range},
    store::{
        reports::tests::{age_file, table},
        tests::TempDir,
    },
    ui::{self, chart::GUTTER},
};

struct Test {
    app: App,
    fred: Receiver<Request>,
    av: Receiver<AvRequest>,
}

fn setup(session: Option<Session>, reports_dir: &Path) -> Test {
    let (fred_tx, fred) = channel();
    let (av_tx, av) = channel();
    let app = App::new(Setup {
        fred: fred_tx,
        alpha_vantage: Some(av_tx),
        today: chrono::Local::now().date_naive(),
        session,
        usage: Usage::default(),
        reports_dir: reports_dir.into(),
    });
    Test { app, fred, av }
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
    let AvRequest::Search { id, .. } = t.av.try_recv().unwrap() else {
        panic!()
    };
    let found = vec![symbol("QQQ", "ETF"), symbol("IBM", "Equity")];
    t.app.on_alpha_vantage(AvResponse::Search {
        id,
        result: Ok(found),
    });
    press(&mut t.app, KeyCode::Enter); // QQQ
    press(&mut t.app, KeyCode::BackTab);
    press(&mut t.app, KeyCode::Down);
    press(&mut t.app, KeyCode::Enter); // IBM
    t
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
        assert_eq!(t.app.fred.plot.range(), Range::Y10);
        press(&mut t.app, KeyCode::Esc);
        press(&mut t.app, KeyCode::Char('1'));
        assert_eq!(t.app.fred.plot.range(), Range::Y1);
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
        assert_eq!(t.app.fred.plot.range(), Range::Y2);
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
        assert!(render(&mut t.app, 100, 30).contains("AV 1/25"));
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
        alpha_vantage: None,
        today: "2024-06-01".parse().unwrap(),
        session: None,
        usage: Usage::default(),
        reports_dir: "unused".into(),
    });
    for tab in [Tab::Stocks, Tab::Fundamentals] {
        app.open_tab(tab);
        let text = render(&mut app, 120, 30);
        assert!(text.contains("ALPHAVANTAGE_KEY"), "{text}");
        assert!(!text.contains("/25"));
    }
}

mod stocks_tab {
    use super::*;

    fn prices(t: &mut Test, interval: Interval, values: &[f64]) {
        let result = Ok(yearly(values));
        t.app.on_alpha_vantage(AvResponse::Prices {
            symbol: "IBM".into(),
            interval,
            result,
        });
    }

    fn data(t: &Test) -> &Data {
        &t.app.stocks.plot.get("IBM").unwrap().data
    }

    #[test]
    fn nothing_is_fetched_until_asked() {
        let mut t = symbols_open(Tab::Stocks, Path::new("unused"));
        assert!(t.av.try_recv().is_err());
        press(&mut t.app, KeyCode::Enter);
        let request = AvRequest::Prices {
            symbol: "IBM".into(),
            interval: Interval::Weekly,
        };
        assert_eq!(t.av.try_recv().unwrap(), request);
        press(&mut t.app, KeyCode::Enter); // hides it; no second request
        press(&mut t.app, KeyCode::Char('r')); // already loading
        assert!(t.av.try_recv().is_err());
        assert_eq!(t.app.symbols.usage.count(t.app.shared.today), 2);
    }

    #[test]
    fn intervals_are_kept_apart() {
        let mut t = symbols_open(Tab::Stocks, Path::new("unused"));
        press(&mut t.app, KeyCode::Enter);
        press(&mut t.app, KeyCode::Char('i')); // monthly, while weekly still loads
        prices(&mut t, Interval::Weekly, &[1.0, 2.0]);
        assert_eq!(*data(&t), Data::Idle);
        press(&mut t.app, KeyCode::Char('i')); // daily
        press(&mut t.app, KeyCode::Char('1'));
        assert_eq!(t.app.stocks.plot.range(), Range::Max);
        assert!(t.app.shared.status.contains("100 days"));
        press(&mut t.app, KeyCode::Char('i')); // weekly again
        assert_eq!(*data(&t), Data::Ready(yearly(&[1.0, 2.0])));
        assert_eq!(t.app.stocks.plot.range(), Range::Y10);
    }

    #[test]
    fn a_failed_reload_keeps_the_old_prices() {
        let mut t = symbols_open(Tab::Stocks, Path::new("unused"));
        press(&mut t.app, KeyCode::Enter);
        prices(&mut t, Interval::Weekly, &[1.0]);
        press(&mut t.app, KeyCode::Char('r'));
        let result = Err("daily limit".into());
        t.app.on_alpha_vantage(AvResponse::Prices {
            symbol: "IBM".into(),
            interval: Interval::Weekly,
            result,
        });
        assert_eq!(*data(&t), Data::Ready(yearly(&[1.0])));
        assert!(t.app.shared.status.contains("daily limit"));
    }

    #[test]
    fn quotes_and_prices_are_drawn() {
        let mut t = symbols_open(Tab::Stocks, Path::new("unused"));
        press(&mut t.app, KeyCode::Enter);
        prices(&mut t, Interval::Weekly, &[100.0, 200.0, 300.0]);
        press(&mut t.app, KeyCode::Char('p'));
        let quote = Quote {
            price: 281.44,
            change_percent: -1.7572,
            date: "2026-12-21".into(),
        };
        t.app.on_alpha_vantage(AvResponse::Quote {
            symbol: "IBM".into(),
            result: Ok(quote),
        });
        let text = render(&mut t.app, 120, 30);
        assert!(text.contains("● IBM 281.44 -1.76%"), "{text}");
        assert!(text.contains("10Y · USD"), "{text}");
    }

    #[test]
    fn only_saved_symbols_are_remembered() {
        let mut t = symbols_open(Tab::Stocks, Path::new("unused"));
        press(&mut t.app, KeyCode::Enter); // plot IBM
        press(&mut t.app, KeyCode::Char('w')); // save IBM, but not QQQ
        let t = setup(Some(t.app.session()), Path::new("unused"));
        assert_eq!(t.app.tab, Tab::Stocks);
        assert_eq!(t.app.symbols.saved(), [symbol("IBM", "Equity")]);
        assert_eq!(*data(&t), Data::Idle);
        assert!(t.av.try_recv().is_err());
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

    fn statement(revenue: &str) -> Report {
        Report {
            tables: vec![
                table(&[
                    ["2025-12-31", revenue, ""],
                    ["2024-12-31", "62000000000", "6000000000"],
                ]),
                table(&[
                    ["2026-09-30", "17000000000", "1"],
                    ["2026-06-30", "16000000000", "2"],
                ]),
            ],
        }
    }

    /// Opens IBM's income statement from the list.
    fn open_report(t: &mut Test) {
        press(&mut t.app, KeyCode::Down);
        press(&mut t.app, KeyCode::Enter);
    }

    fn answer(t: &mut Test, result: Result<Report, String>) {
        t.app.on_alpha_vantage(AvResponse::Report {
            symbol: "IBM".into(),
            kind: KIND,
            result,
        });
    }

    fn expected_request() -> AvRequest {
        AvRequest::Report {
            symbol: "IBM".into(),
            kind: KIND,
        }
    }

    #[test]
    fn loads_saves_and_shows_a_report() {
        let dir = TempDir::new("show");
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        open_report(&mut t);
        assert_eq!(t.av.try_recv().unwrap(), expected_request());
        assert!(render(&mut t.app, 120, 40).contains("Loading..."));
        answer(&mut t, Ok(statement("67536000000")));
        let csv = std::fs::read_to_string(dir.0.join("IBM/income_statement_annual.csv")).unwrap();
        assert!(
            csv.starts_with("fiscalDateEnding,totalRevenue,netIncome\n2025-12-31,67536000000,\n"),
            "{csv}"
        );

        let text = render(&mut t.app, 120, 40);
        assert!(text.contains("IBM · Income statement · Annual"), "{text}");
        assert!(text.contains("2025-12-31  2024-12-31"), "{text}");
        assert!(text.contains("67.54B      62.00B"), "{text}");
        assert!(
            text.contains("Total revenue  67,536,000,000  2025-12-31"),
            "{text}"
        );

        press(&mut t.app, KeyCode::Char('a'));
        assert_eq!(t.app.fundamentals.period, Period::Quarterly);
        assert!(render(&mut t.app, 120, 40).contains("17.00B"));
        click(&mut t.app, "Net income");
        assert_eq!(t.app.fundamentals.selected_field().unwrap().0, "netIncome");
        assert!(t.av.try_recv().is_err()); // one request covered both tables
    }

    #[test]
    fn files_from_today_are_used_instead_of_a_request() {
        let dir = TempDir::new("today");
        ReportStore::new(dir.0.clone())
            .save("IBM", KIND, &statement("67536000000"))
            .unwrap();
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        open_report(&mut t);
        assert!(t.av.try_recv().is_err());
        assert!(render(&mut t.app, 120, 40).contains("67.54B"));
    }

    #[test]
    fn older_files_are_replaced_or_kept_as_a_fallback() {
        let dir = TempDir::new("older");
        ReportStore::new(dir.0.clone())
            .save("IBM", KIND, &statement("50000000000"))
            .unwrap();
        for file in KIND.files() {
            age_file(&dir.0.join("IBM").join(file), 3);
        }
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        open_report(&mut t);
        assert_eq!(t.av.try_recv().unwrap(), expected_request());
        assert!(render(&mut t.app, 120, 40).contains("50.00B")); // shown meanwhile

        answer(&mut t, Err("daily limit".into()));
        assert!(t.app.shared.status.starts_with("Showing the copy from"));
        assert!(render(&mut t.app, 120, 40).contains("50.00B"));

        press(&mut t.app, KeyCode::Esc);
        press(&mut t.app, KeyCode::Enter); // try again
        assert_eq!(t.av.try_recv().unwrap(), expected_request());
        answer(&mut t, Ok(statement("67536000000")));
        let text = render(&mut t.app, 120, 40);
        assert!(text.contains("67.54B") && !text.contains("50.00B"));
    }

    #[test]
    fn deleting_the_cache_needs_confirming() {
        let dir = TempDir::new("confirm");
        ReportStore::new(dir.0.clone())
            .save("IBM", KIND, &statement("1"))
            .unwrap();
        let mut t = symbols_open(Tab::Fundamentals, &dir.0);
        open_report(&mut t);
        press(&mut t.app, KeyCode::Esc);
        press(&mut t.app, KeyCode::Char('x'));
        assert!(t.app.shared.status.contains("IBM?"));
        press(&mut t.app, KeyCode::Char('q')); // means no, and does not quit
        assert!(!t.app.quit);
        assert!(dir.0.join("IBM").exists());
        for key in ['x', 'X'] {
            ReportStore::new(dir.0.clone())
                .save("IBM", KIND, &statement("1"))
                .unwrap();
            press(&mut t.app, KeyCode::Char(key));
            press(&mut t.app, KeyCode::Char('y'));
            assert!(!dir.0.join("IBM").exists());
            assert_eq!(t.app.shared.status, "Deleted 2 CSV files");
        }
        assert!(t.app.fundamentals.open.is_none());
        press(&mut t.app, KeyCode::Enter); // now it is fetched again
        assert_eq!(t.av.try_recv().unwrap(), expected_request());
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
        let years: Vec<String> = (2000..2026).rev().map(|y| format!("{y}-12-31")).collect();
        let rows: Vec<[&str; 3]> = years.iter().map(|y| [y.as_str(), "5", "6"]).collect();
        answer(
            &mut t,
            Ok(Report {
                tables: vec![table(&rows), table(&rows)],
            }),
        );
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
}
