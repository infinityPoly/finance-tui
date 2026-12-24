# fred-tui

A terminal app for looking at economic data, stock prices and company
financials. It is written in Rust with [ratatui](https://ratatui.rs).

| Tab | What it does | Data from |
|---|---|---|
| `F1` Lists | Loads ready-made or your own lists of series and stocks | – |
| `F2` FRED | Searches economic series and plots them together or separately | [FRED](https://fred.stlouisfed.org) |
| `F3` Stocks | Plots daily closing prices, adjusted for splits | [Tiingo](https://www.tiingo.com) |
| `F4` Fundamentals | Shows a company's reports and ratios, and compares companies | [SEC EDGAR](https://www.sec.gov/edgar), Tiingo, FRED |

- [Getting started](#getting-started)
- [Keys](#keys)
- [How it fits together](#how-it-fits-together)
- [Components](#components)
- [Design decisions](#design-decisions)
- [Files the app writes](#files-the-app-writes)
- [Working on the code](#working-on-the-code)

## Getting started

You need:

- Rust 1.89 or newer.
- For SEC reports: `bash`, and `python3` with its `venv` module. The rest of the
  app works without them.
- A terminal of at least 60 x 17 characters.

Create a file named `.env` in the project folder. Git ignores it.

```
FRED_KEY=<your key>
TIINGO_KEY=<your key>
SEC_CONTACT=<your email address>
```

| Setting | Needed for | Where to get it |
|---|---|---|
| `FRED_KEY` | Starting the app | [Free key from FRED](https://fred.stlouisfed.org/docs/api/api_key.html) |
| `TIINGO_KEY` | Symbol search, prices, dividends and splits | Free account at Tiingo |
| `SEC_CONTACT` | Company reports and ratios | Your own address. The SEC asks automated tools to say who runs them |

Then start it from the project folder, as the app looks for its files there:

```bash
cargo run
```

The first build also sets up Python for the SEC reports, inside `python/.env`.
It downloads Python 3.12 and the EdgarTools library, and leaves your own Python
as it is. If that fails, the build shows a warning and the next one tries again.

## Keys

The bottom line of the screen shows the most useful keys for where you are.

**Everywhere**

| Key | Action |
|---|---|
| `F1`–`F4`, `[` `]` | Switch tabs |
| `Tab`, `Shift+Tab` | Next or previous panel |
| `↑` `↓` or `j` `k`, `PgUp` `PgDn`, `Home` `End` | Move through a list |
| `/` | Search (not in Lists) |
| `S` | Save what the tab holds as a list, or overwrite one |
| `D` | Clear the tab (not in Lists) |
| `q`, `Ctrl+C` | Quit. While typing, only `Ctrl+C` does |

**Plots** (FRED, Stocks, and comparisons in Fundamentals)

| Key | Action |
|---|---|
| `1`–`5` | Range: 1, 2, 5 or 10 years, or everything |
| `v` | All series in one chart, or one chart for each |
| `s` | Scaling: Auto, Raw, Indexed, Min-max |
| `PgUp` `PgDn` | Scroll through separate charts |
| `e` | Export the visible series to a CSV file |

**Each tab**

| Tab | Keys |
|---|---|
| Lists | `Enter` load, `a` add to what is in the tab, `d` delete your own list, `→` `←` go into and out of its contents |
| FRED | `Enter` add a result, or show and hide a series; `d` remove |
| Stocks | `Enter` add a result, or plot and hide a stock; `r` download again; `w` keep for next time; `d` remove |
| Fundamentals, list | `Enter` open; `→` `←` expand and collapse one, `+` `-` all; `Space` pick for comparison; `w` keep; `d` remove; `x` delete its files, `X` those of all |
| Fundamentals, report | `?` explain the terms; `↑` `↓` choose the field in the chart; `←` `→` move through periods; `a` annual or quarterly; `c` compare the picked stocks; `r` download again; `Esc` back |

The mouse works too: click tabs, buttons and rows, use the wheel to scroll, and
hover over a chart to read its values. Not every terminal passes on the mouse.

## How it fits together

```
   keys, mouse                                       screen
        |                                               ^
        v                                               |
  +-----------+   changes   +-------------+   reads  +------+
  |  main.rs  | ----------> |     App     | -------> |  ui  |
  |   loop    |             | state, tabs |          +------+
  +-----------+             +-------------+
        ^                     |         ^
        | answers    requests |         | read and saved
        | (channels) (channels)         v
        |                     v     +-------+
  +------------------------------+  | store |--> files
  |  one worker thread for each: |  +-------+
  |  FRED, rates, Tiingo, SEC    |
  +------------------------------+
        |                    |
        v                    v
   FRED, Tiingo        Python script --> SEC
```

`main.rs` runs a loop, and each round does four things:

1. Draws the screen, but only if something changed.
2. Passes on the keys and mouse events that are waiting. If there are none, it
   waits for up to 50 milliseconds.
3. Passes on the answers that worker threads have sent.
4. Saves the session if it changed.

Everything the app knows is in one struct, `App`. Input and answers change it,
and drawing shows it. Drawing itself only updates things that depend on what is
shown, such as scroll positions, where the buttons are, and the comparison plot.

### Example: opening a company's ratios

1. `Enter` goes from `main.rs` to `App::on_key` in `app.rs`, and from there to
   the open tab in `tabs/fundamentals.rs`.
2. The tab asks `symbols.rs` for the report. `reports.rs` works out what that
   takes: ratios need SEC reports and Tiingo prices.
3. `reports.rs` first looks in memory and then on disk. It asks for a download
   only if something is missing or too old.
4. `symbols.rs` queues the requests, one queue for each source, and sends them
   through a channel to the worker threads in `api/`.
5. The answers come back through another channel. `reports.rs` saves them as CSV
   files, and `ratios.rs` works out the ratios.
6. If the company does not report in dollars, `symbols.rs` now also asks FRED
   for the exchange rate. The ratios are worked out again when it arrives.
7. The next time the screen is drawn, `ui/fundamentals.rs` shows the table.

## Components

### Running the app

| File | Job |
|---|---|
| `src/main.rs` | Reads the keys, starts the worker threads, runs the loop |
| `src/app.rs` | Holds all state, and decides which tab gets a key, click or answer |
| `src/nav.rs` | Shared by the tabs: moving between panels and in lists, the search box, finding what was clicked |

### `src/tabs/`: what each tab holds and does

| File | Job |
|---|---|
| `fred.rs` | Search for series and plot them. The simplest full tab, so a good first one to read |
| `stocks.rs` | Plot closing prices, and keep them up to date while the tab is open |
| `fundamentals.rs` | Open reports, compare companies, explain terms, delete saved files |
| `lists.rs` | Load, add and delete lists, and the form that saves one |

### `src/ui/`: drawing

| File | Job |
|---|---|
| `mod.rs` | Divides the screen: tab bar, the open tab, status line, key hints |
| `fred.rs`, `stocks.rs`, `fundamentals.rs`, `lists.rs` | Draw one tab each |
| `terms.rs` | The explanations that `?` shows |
| `plot_panel.rs` | The plot area with its buttons, for one chart or several |
| `chart.rs` | One line chart, with axes and a crosshair for the mouse |
| `widgets.rs` | Small shared pieces: panels, lists, search boxes, scrolling text |
| `format.rs` | Numbers and field names as readable text |

### `src/api/`: getting data

| File | Job |
|---|---|
| `mod.rs` | The worker thread, the HTTP client, and the requests and answers for stocks |
| `fred.rs` | Series search and values, and exchange rates |
| `tiingo.rs` | Symbol search. One request brings all prices, dividends and splits of a stock |
| `sec.rs` | Runs the Python script and reads its answer |

### Data and calculations

| File | Job |
|---|---|
| `src/symbols.rs` | What Stocks and Fundamentals share: symbol search, the list of symbols, queues of requests |
| `src/reports.rs` | Which reports are in memory, on their way, or need a download |
| `src/report.rs` | The kinds of report, where each comes from, and the table they all use |
| `src/ratios.rs` | Margins, returns, growth, debt and price ratios |
| `src/splits.rs` | Puts old prices and per-share figures in terms of today's shares |
| `src/series.rs` | Ranges, scaling and finding the nearest value of a series |
| `src/plot.rs` | A set of plotted series, with its range, scaling and view |
| `src/lists.rs`, `src/premade_lists.json` | What a list is, and the seven that come with the app |
| `src/terms.rs` | Plain explanations of reports, fields and ratios |

### `src/store/`: files

| File | Job |
|---|---|
| `mod.rs` | Finds the state folder, and writes files safely |
| `session.rs` | What the app remembers between runs |
| `lists.rs` | Your own lists, together with the ready-made ones |
| `reports.rs` | Reports and prices as CSV files |
| `export.rs` | The CSV files that `e` makes |

### Python and the build

| File | Job |
|---|---|
| `python/sec_reports.py` | Prints one company's reports as JSON |
| `python/setup.sh` | Installs what that script needs into `python/.env` |
| `python/requirements.txt` | The version of EdgarTools to use |
| `build.rs` | Runs `setup.sh` during the build when it is needed |

## Design decisions

**Threads instead of async.** Each source has a worker thread that handles one
request at a time, so a slow download never freezes the screen. A few threads
and channels are enough here, and simpler than async Rust.

**State apart from drawing.** `tabs/` decides what happens and `ui/` shows it.
Tests can press keys and check the result without a real terminal.

**Few requests.** Tiingo's free plan allows 50 requests an hour, and the SEC
asks for at most ten a second. So the app:

- keeps what it downloads about stocks. Data from Tiingo is good until the next
  day's prices are out, which it takes to be 23:00 UTC on weekdays. SEC reports
  and exchange rates are good until the end of the day. Series in the FRED tab
  are not kept, and load again at each start;
- updates prices only while the Stocks tab is open, and only for visible stocks;
- drops the Tiingo requests that are waiting when its limit is reached, and does
  not repeat failed downloads by itself. `r` tries again;
- leaves at least a second between two companies at the SEC.

If a download fails and there is an older copy, the app shows that and says how
old it is.

**Python only for the SEC.** Companies use many different names for the same
figure, and often do not report the fourth quarter separately. EdgarTools
already handles that. The script runs as a separate program and prints JSON, so
the Rust code does not depend on Python in any other way.

**Splits.** After a 4-for-1 split, a share costs a quarter as much, which would
look like a crash. The files keep the figures as they were published, and the
app adjusts them when it shows them:

- Prices are adjusted when stocks share a chart. Separate charts show the actual
  closing prices.
- Earnings per share, share counts and dividends are always adjusted. If the
  splits are not known, the screen says so.
- Tiingo also lists spin-offs as splits. They change the price but not the
  number of shares, so only the price is adjusted for them.

**Scaling.** Series with different units cannot share an axis as they are.
*Auto* shows real values if all units are the same, and otherwise indexes them:
each series is 100 on the first date by which all have started. *Min-max*
stretches each series from 0 to 100. It is also used when indexing is not
possible, such as for a series with negative values at the start.

**Ratios.** Quarterly ratios use the last four quarters for amounts earned over
time, such as revenue, and the end of the quarter for balances. A ratio stays
empty if a figure it needs is missing. For foreign companies, prices are
converted to the currency of the reports, and the app allows for US-listed
shares that stand for more or less than one ordinary share.

**Keys stay private.** Web addresses and API keys are removed from error messages
before they are shown. Your email address goes only to the SEC.

## Files the app writes

| Where | What |
|---|---|
| `~/.local/state/fred-tui/session.json` | Series, symbols and plot settings from the last run |
| `~/.local/state/fred-tui/lists.json` | Your own lists |
| `fundamentals/<SYMBOL>/*.csv` | Prices and reports. Exchange rates are here too, under the currency |
| `exports/fred-<date>-<time>.csv` | Exports, always with the real values |
| `python/.env/` | Python for the SEC reports, and what EdgarTools has downloaded |

The first two are the locations on Linux. The other three are in the project
folder, and Git ignores them. All can be deleted while the app is closed: you
lose your session, lists or exports, but the rest is downloaded again.

## Working on the code

```bash
cargo test
```

```bash
cargo clippy --all-targets
```

```bash
cargo doc --no-deps --document-private-items --open
```

The last one shows the descriptions in the code as web pages. Most tests are
next to the code they check. Those in `src/app_tests.rs` use the whole app, with
a screen in memory and made-up answers, so no test needs the internet or a key.

**A good order for reading:** `main.rs`, `app.rs`, `tabs/fred.rs`, `ui/fred.rs`,
then `api/mod.rs`.

**Small changes to start with:**

- *Another ready-made list:* add it to `src/premade_lists.json`, and its name to
  the test in `src/lists.rs`.
- *Another ratio:* add its name to `COLUMNS` and its formula to
  `Company::ratios`, both in `src/ratios.rs` and in the same position. Then
  explain it in `src/terms.rs`; a test fails if you forget.
- *Another exchange rate:* add its FRED series to `rate_series` in
  `src/api/fred.rs`.
