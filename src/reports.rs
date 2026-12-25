//! Prices and company reports in memory: what is loaded, on its way, or still
//! needed. Shared by the Stocks and Fundamentals tabs.

use std::collections::{HashMap, HashSet};

// chrono: `DateTime<Utc>` and `DateTime<Local>` are moments in time, in UTC or
// in the computer's own time zone. `NaiveDate` is only a day.
use chrono::{DateTime, Datelike, Days, Local, NaiveDate, NaiveTime, Utc, Weekday};

use crate::{
    api::{NewReports, Source},
    assumptions::{Assumptions, Valuations},
    ratios::{Inputs, compute},
    report::{Period, Report, ReportKind, Table},
    splits::{self, Split, adjust_table},
    store::reports::ReportStore,
    valuation::{self, Valued},
};

/// Which report: the symbol and the kind. `type` gives a longer type a short
/// name.
pub type Key = (String, ReportKind);
/// What one download brings: everything a source has on a symbol.
pub type Download = (String, Source);

/// Why reports are wanted, which decides what to download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fetch {
    /// For the app's own needs. Does not repeat failed downloads.
    Automatic,
    /// The user asked to see something.
    Asked,
    /// The user asked for new data, even if there is some from today.
    Again,
}

/// A report in memory, and how fresh and complete it is.
pub struct Loaded {
    pub report: Report,
    /// When it was downloaded. If worked out, that of the oldest part.
    pub fetched: DateTime<Local>,
    /// What some of the worked out figures lack.
    pub missing: Option<&'static str>,
}

/// All reports in memory, and what is known about downloads. A `HashMap` finds
/// a value by its key, and a `HashSet` only knows whether something is in it.
pub struct Reports {
    loaded: HashMap<Key, Loaded>,
    loading: HashSet<Download>,
    /// With the reasons.
    failed: HashMap<Download, String>,
    store: ReportStore,
    /// What the user changed about the valuations.
    pub valuations: Valuations,
    /// Today's valuations, with the assumptions that they were made with.
    valued: HashMap<String, (Assumptions, Option<Valued>)>,
}

/// Closing prices are out by 23:00 UTC, which is 6 or 7 pm in New York.
/// Returns when that last happened. Ignores holidays, which only means one
/// download without news.
fn last_close(now: DateTime<Utc>) -> DateTime<Utc> {
    let ready = NaiveTime::from_hms_opt(23, 0, 0).expect("a valid time");
    let mut close = now.date_naive().and_time(ready).and_utc();
    while close > now || matches!(close.weekday(), Weekday::Sat | Weekday::Sun) {
        close = close - Days::new(1);
    }
    close
}

impl Reports {
    /// Starts empty. Files are read when their reports are first needed.
    pub fn new(store: ReportStore) -> Self {
        Self {
            loaded: HashMap::new(),
            loading: HashSet::new(),
            failed: HashMap::new(),
            store,
            valuations: Valuations::default(),
            valued: HashMap::new(),
        }
    }

    /// A report, if it is in memory.
    pub fn get(&self, key: &Key) -> Option<&Loaded> {
        self.loaded.get(key)
    }

    /// Whether something that this report needs is on its way.
    pub fn is_loading(&self, (symbol, kind): &Key) -> bool {
        let mut sources = kind.sources().iter();
        sources.any(|source| self.loading.contains(&(symbol.clone(), *source)))
            || kind
                .is_calculated()
                .then(|| self.rate_for(symbol))
                .flatten()
                .is_some_and(|rate| self.loading.contains(&rate))
    }

    /// The exchange rate that a company's ratios need: prices are in dollars,
    /// but reports may not be. Unknown until there are reports.
    fn rate_for(&self, symbol: &str) -> Option<Download> {
        let income = self.get(&(symbol.to_string(), ReportKind::IncomeStatement))?;
        let currency = income.report.table(Period::Annual).currency()?;
        (currency != "USD").then(|| (currency.to_string(), Source::Fred))
    }

    /// Why a report could not be downloaded.
    pub fn problem(&self, (symbol, kind): &Key) -> Option<&str> {
        let mut sources = kind.sources().iter();
        sources.find_map(|source| Some(self.failed.get(&(symbol.clone(), *source))?.as_str()))
    }

    /// Whether all that a source has on a symbol is here and still new enough:
    /// prices from after the last close, what funds and firms hold from the last
    /// seven days, and the rest from today.
    fn is_current(&self, (symbol, source): &Download, today: NaiveDate) -> bool {
        source.reports().iter().all(|kind| {
            let loaded = self.loaded.get(&(symbol.clone(), *kind));
            loaded.is_some_and(|loaded| match source {
                Source::Tiingo => loaded.fetched >= last_close(Utc::now()),
                Source::Sec | Source::Fred => loaded.fetched.date_naive() == today,
                // These are only filed once a quarter.
                Source::SecEtf | Source::Sec13f | Source::SecNames => {
                    loaded.fetched.date_naive() + Days::new(7) > today
                }
            })
        })
    }

    /// A report's table for reading and charting, in today's shares.
    pub fn table(&self, key: &Key, period: Period) -> Option<Table> {
        let table = self.loaded.get(key)?.report.table(period);
        Some(match self.splits(&key.0) {
            Some(splits) if key.1.is_adjusted_here() => adjust_table(key.1, table, &splits),
            _ => table.clone(),
        })
    }

    /// A company's splits. `None` if they are not known, which is not the same
    /// as an empty list for a company that never had any.
    pub fn splits(&self, symbol: &str) -> Option<Vec<Split>> {
        let loaded = self.loaded.get(&(symbol.to_string(), ReportKind::Splits))?;
        Some(splits::from_table(loaded.report.table(Period::Annual)))
    }

    /// Works out what must be downloaded to show these reports, after reading
    /// what is on disk. Those never seen before come first, so that a limited
    /// number of requests goes furthest. Marks the result as loading.
    pub fn needed(&mut self, wanted: &[Key], fetch: Fetch, today: NaiveDate) -> Vec<Download> {
        let mut needed: Vec<Download> = Vec::new();
        for (symbol, kind) in wanted {
            for source in kind.sources() {
                self.need((symbol.clone(), *source), fetch, today, &mut needed);
            }
            if kind.is_calculated()
                && let Some(rate) = self.rate_for(symbol)
            {
                self.need(rate, fetch, today, &mut needed);
            }
        }
        needed.sort_by_key(|(symbol, source)| {
            self.loaded
                .contains_key(&(symbol.clone(), source.reports()[0])) // stable
        });
        self.loading.extend(needed.iter().cloned());
        needed
    }

    /// Whether a report can be shown without a download. Looks on disk too.
    pub fn is_ready(&mut self, (symbol, kind): &Key, today: NaiveDate) -> bool {
        kind.sources().iter().all(|source| {
            let download = (symbol.clone(), *source);
            self.read_from_disk(&download);
            self.is_current(&download, today)
        })
    }

    /// Adds a download to those needed, unless there is no point.
    fn need(
        &mut self,
        download: Download,
        fetch: Fetch,
        today: NaiveDate,
        needed: &mut Vec<Download>,
    ) {
        self.read_from_disk(&download);
        if fetch != Fetch::Automatic {
            self.failed.remove(&download);
        }
        let skip = (fetch != Fetch::Again && self.is_current(&download, today))
            || self.loading.contains(&download)
            || self.failed.contains_key(&download)
            || needed.contains(&download);
        if !skip {
            needed.push(download);
        }
    }

    /// Like `needed`, for the exchange rate that goes with a company's reports.
    pub fn needed_rate(&mut self, symbol: &str, today: NaiveDate) -> Vec<Download> {
        let mut needed = Vec::new();
        if let Some(rate) = self.rate_for(symbol) {
            self.need(rate, Fetch::Automatic, today, &mut needed);
        }
        self.loading.extend(needed.iter().cloned());
        needed
    }

    /// Reads what a source brought before. Only takes complete sets, so that
    /// files of earlier versions of the app, which used other sources, are
    /// replaced instead of shown.
    fn read_from_disk(&mut self, (symbol, source): &Download) {
        let key = |kind: ReportKind| (symbol.clone(), kind);
        let kinds = source.reports();
        if kinds
            .iter()
            .any(|kind| self.loaded.contains_key(&key(*kind)))
        {
            return;
        }
        let load = |kind: &ReportKind| Some((*kind, self.store.load(symbol, *kind).ok()??));
        let Some(reports) = kinds.iter().map(load).collect::<Option<Vec<_>>>() else {
            return;
        };
        for (kind, (report, fetched)) in reports {
            self.insert(key(kind), report, fetched);
        }
        self.calculate_with(&(symbol.clone(), *source));
    }

    /// Puts a report in memory, in place of an older one.
    fn insert(&mut self, key: Key, report: Report, fetched: DateTime<Local>) {
        let loaded = Loaded {
            report,
            fetched,
            missing: None,
        };
        self.loaded.insert(key, loaded);
    }

    /// Takes back a download that is no longer wanted. It can be asked for again.
    pub fn stop(&mut self, download: &Download) {
        self.loading.remove(download);
    }

    /// Takes back a download that cannot be done.
    pub fn cancel(&mut self, download: Download, reason: &str) {
        self.loading.remove(&download);
        self.failed.insert(download, reason.into());
    }

    /// Returns a message, unless nobody is waiting for this any more.
    /// Saves new reports to files. After a failure, older reports stay.
    pub fn on_answer(
        &mut self,
        download: Download,
        result: Result<NewReports, String>,
    ) -> Option<String> {
        if !self.loading.remove(&download) {
            return None; // the symbol was removed or its cache deleted meanwhile
        }
        let (symbol, source) = &download;
        let what = format!("{symbol} {} from {}", source.contents(), source.name());
        match result {
            Ok(reports) => {
                let mut problem = None;
                for (kind, report) in reports {
                    if let Err(error) = self.store.save(symbol, kind, &report) {
                        problem = Some(error);
                    }
                    self.insert((symbol.clone(), kind), report, Local::now());
                }
                self.calculate_with(&download);
                Some(match problem {
                    None => format!("Loaded {what}"),
                    Some(error) => format!("Loaded {what}, but could not save it: {error:#}"),
                })
            }
            Err(error) => {
                let old = self.loaded.get(&(symbol.clone(), source.reports()[0]));
                let message = match old {
                    Some(old) => {
                        let date = old.fetched.date_naive();
                        format!("Using {symbol} {} of {date}. {error}", source.contents())
                    }
                    None => format!("{symbol} {}: {error}", source.contents()),
                };
                self.failed.insert(download, error);
                Some(message)
            }
        }
    }

    /// Works out again what uses a download.
    fn calculate_with(&mut self, download: &Download) {
        if download.1 != Source::Fred {
            return self.calculate(&download.0);
        }
        let symbols: HashSet<String> = self.loaded.keys().map(|(id, _)| id.clone()).collect();
        for symbol in symbols {
            if self.rate_for(&symbol).as_ref() == Some(download) {
                self.calculate(&symbol);
            }
        }
    }

    /// Today's valuation of a company, with what went into it.
    pub fn valued(&self, symbol: &str) -> Option<&Valued> {
        self.valued.get(symbol)?.1.as_ref()
    }

    /// Works out again the companies whose assumptions the user has changed.
    pub fn revalue(&mut self) {
        let changed = |(symbol, (used, _)): (&String, &(Assumptions, _))| {
            (*used != self.valuations.of(symbol)).then(|| symbol.clone())
        };
        let changed: Vec<String> = self.valued.iter().filter_map(changed).collect();
        for symbol in changed {
            self.calculate(&symbol);
        }
    }

    /// Works out a company's ratios and valuation again, once all its SEC
    /// reports are there. Prices and exchange rates may be missing: then so are
    /// the figures that use them.
    fn calculate(&mut self, symbol: &str) {
        let get = |kind| self.loaded.get(&(symbol.to_string(), kind));
        let (Some(income), Some(balance), Some(cash_flow), Some(eps), Some(shares)) = (
            get(ReportKind::IncomeStatement),
            get(ReportKind::BalanceSheet),
            get(ReportKind::CashFlow),
            get(ReportKind::Eps),
            get(ReportKind::Shares),
        ) else {
            return;
        };
        let prices = get(ReportKind::Prices);
        let rate = self.rate_for(symbol);
        let rates = rate
            .as_ref()
            .and_then(|(currency, _)| self.get(&(currency.clone(), ReportKind::ExchangeRate)));
        let inputs = Inputs {
            income: &income.report,
            balance: &balance.report,
            cash_flow: &cash_flow.report,
            eps: &eps.report,
            shares: &shares.report,
            splits: self.splits(symbol),
            prices: prices.map(|l| &l.report),
            rates: rates.map(|l| &l.report),
        };
        let assumptions = self.valuations.of(symbol);
        let (dcf, today) = valuation::compute(&inputs, &assumptions);
        let calculated = [
            (ReportKind::Ratios, compute(&inputs)),
            (ReportKind::Dcf, dcf),
        ];
        let fetched = prices.map_or(income.fetched, |p| p.fetched.min(income.fetched));
        let missing = if prices.is_none() {
            Some("prices missing")
        } else if rate.is_some() && rates.is_none() {
            Some("exchange rate missing")
        } else if inputs.lacks_listed_share() {
            Some("US share size unknown")
        } else {
            None
        };
        self.valued.insert(symbol.into(), (assumptions, today));
        for (kind, report) in calculated {
            // The file is only for the user: these are always worked out again.
            let _ = self.store.save(symbol, kind, &report);
            let loaded = Loaded {
                report,
                fetched,
                missing,
            };
            self.loaded.insert((symbol.to_string(), kind), loaded);
        }
    }

    /// Forgets a symbol, or all of them, but leaves the files.
    pub fn forget(&mut self, symbol: Option<&str>) {
        let keep = |id: &str| symbol.is_some_and(|symbol| symbol != id);
        self.loaded.retain(|(id, _), _| keep(id));
        self.loading.retain(|(id, _)| keep(id));
        self.failed.retain(|(id, _), _| keep(id));
        self.valued.retain(|id, _| keep(id));
    }

    /// Deletes the files of a symbol, or of all, and returns how many.
    pub fn delete(&mut self, symbol: Option<&str>) -> anyhow::Result<usize> {
        self.forget(symbol);
        match symbol {
            Some(symbol) => self.store.delete(symbol),
            None => self.store.delete_all(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks the last close before and after 23:00 UTC, and over a weekend.
    #[test]
    fn prices_are_fetched_once_per_close() {
        let last = |now: &str| last_close(now.parse().unwrap()).to_rfc3339();
        assert_eq!(last("2026-12-22T23:30:00Z"), "2026-12-22T23:00:00+00:00");
        assert_eq!(last("2026-12-22T22:30:00Z"), "2026-12-21T23:00:00+00:00");
        // On Sunday and on Monday before the close, Friday's is the last.
        assert_eq!(last("2026-12-20T12:00:00Z"), "2026-12-18T23:00:00+00:00");
        assert_eq!(last("2026-12-21T15:00:00Z"), "2026-12-18T23:00:00+00:00");
    }
}
