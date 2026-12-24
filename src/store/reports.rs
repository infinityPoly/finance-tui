//! Fundamental reports as CSV files, one folder per symbol. The files are
//! also the cache: a file's modification date says when it was downloaded.

use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

// anyhow: `bail!` returns an error with a message.
use anyhow::{Result, bail};
// chrono: `DateTime<Local>` is a moment in the computer's own time zone.
use chrono::{DateTime, Local};

use super::write_atomically;
use crate::report::{OLD_FILES, Report, ReportKind, Table};

/// The folder with the CSV files.
pub struct ReportStore {
    dir: PathBuf,
}

impl ReportStore {
    /// Only remembers the folder. It is made when the first file is saved.
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// Symbols come from the network, so check before using one as a folder.
    fn symbol_dir(&self, symbol: &str) -> Result<PathBuf> {
        let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
        if symbol.is_empty() || symbol.starts_with('.') || !symbol.chars().all(allowed) {
            bail!("{symbol:?} cannot be used as a folder name");
        }
        Ok(self.dir.join(symbol))
    }

    /// Returns the folder the files were written to.
    /// The csv package turns the rows into text in memory, which is then
    /// written at once.
    pub fn save(&self, symbol: &str, kind: ReportKind, report: &Report) -> Result<PathBuf> {
        let dir = self.symbol_dir(symbol)?;
        for (file, table) in kind.files().iter().zip(&report.tables) {
            let mut csv = csv::Writer::from_writer(Vec::new());
            if !table.columns.is_empty() {
                csv.write_record(&table.columns)?;
            }
            for row in &table.rows {
                csv.write_record(row)?;
            }
            write_atomically(&dir.join(file), &csv.into_inner()?)?;
        }
        Ok(dir)
    }

    /// The saved report and when it was downloaded, if all of it is there.
    pub fn load(
        &self,
        symbol: &str,
        kind: ReportKind,
    ) -> Result<Option<(Report, DateTime<Local>)>> {
        let dir = self.symbol_dir(symbol)?;
        let mut tables = Vec::new();
        let mut oldest = Local::now();
        for file in kind.files() {
            let path = dir.join(file);
            let modified = match fs::metadata(&path) {
                Ok(metadata) => metadata.modified()?,
                Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e.into()),
            };
            oldest = oldest.min(modified.into());
            tables.push(read_table(&path)?);
        }
        Ok(Some((Report { tables }, oldest)))
    }

    /// Deletes one symbol's reports and returns how many files that was.
    pub fn delete(&self, symbol: &str) -> Result<usize> {
        delete_reports_in(&self.symbol_dir(symbol)?)
    }

    /// Deletes the reports of all symbols and returns how many files that was.
    pub fn delete_all(&self) -> Result<usize> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(e.into()),
        };
        let mut count = 0;
        for entry in entries {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                count += delete_reports_in(&entry.path())?;
            }
        }
        Ok(count)
    }
}

/// Reads a CSV file. Its first line has the names of the columns.
fn read_table(path: &Path) -> Result<Table> {
    let mut reader = csv::Reader::from_path(path)?;
    let columns = reader.headers()?.iter().map(String::from).collect();
    let rows = reader
        .records()
        .map(|record| Ok(record?.iter().map(String::from).collect()))
        .collect::<Result<_>>()?;
    Ok(Table { columns, rows })
}

/// Deletes only the files this app writes, then the folder if that empties it.
fn delete_reports_in(dir: &Path) -> Result<usize> {
    let mut count = 0;
    let kinds = ReportKind::LISTED
        .iter()
        .chain([&ReportKind::Prices, &ReportKind::ExchangeRate]);
    let files = kinds.flat_map(|kind| kind.files());
    for file in files.chain(&OLD_FILES) {
        match fs::remove_file(dir.join(file)) {
            Ok(()) => count += 1,
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    let _ = fs::remove_dir(dir); // fails, as it should, when other files remain
    Ok(count)
}

#[cfg(test)]
pub mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;
    use crate::store::tests::TempDir;

    /// Makes a small income statement. Tests elsewhere use it too.
    pub fn table(rows: &[[&str; 3]]) -> Table {
        Table {
            columns: ["fiscalDateEnding", "totalRevenue", "netIncome"]
                .map(String::from)
                .to_vec(),
            rows: rows
                .iter()
                .map(|row| row.map(String::from).to_vec())
                .collect(),
        }
    }

    /// Makes a file look as if it was written some days ago.
    pub fn age_file(path: &Path, days: u64) {
        let time = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    }

    /// A report with an annual table and an empty quarterly one.
    fn statement() -> Report {
        Report {
            tables: vec![
                table(&[["2025-12-31", "67", ""], ["2024-12-31", "62", "6"]]),
                Table::default(),
            ],
        }
    }

    /// What is saved can be loaded again, unless one of the files is missing.
    #[test]
    fn round_trip_with_dates() {
        let dir = TempDir::new("reports");
        let store = ReportStore::new(dir.0.clone());
        let kind = ReportKind::IncomeStatement;
        assert!(store.load("IBM", kind).unwrap().is_none());
        store.save("IBM", kind, &statement()).unwrap();
        let today = Local::now().date_naive();
        let (report, fetched) = store.load("IBM", kind).unwrap().unwrap();
        assert_eq!((report, fetched.date_naive()), (statement(), today));

        // The older of the two files decides the date.
        age_file(&dir.0.join("IBM/income_statement_quarterly.csv"), 3);
        assert!(store.load("IBM", kind).unwrap().unwrap().1.date_naive() < today);
        fs::remove_file(dir.0.join("IBM/income_statement_quarterly.csv")).unwrap();
        assert!(store.load("IBM", kind).unwrap().is_none());
    }

    /// Files that the app did not write stay, and so do their folders.
    #[test]
    fn deleting_leaves_other_files_alone() {
        let dir = TempDir::new("delete");
        let store = ReportStore::new(dir.0.clone());
        for symbol in ["IBM", "MSFT", "TSCO.LON"] {
            store
                .save(symbol, ReportKind::IncomeStatement, &statement())
                .unwrap();
        }
        fs::write(dir.0.join("MSFT/notes.csv"), "mine").unwrap();
        fs::write(dir.0.join("readme.txt"), "mine").unwrap();

        assert_eq!(store.delete("IBM").unwrap(), 2);
        assert!(!dir.0.join("IBM").exists());
        assert!(dir.0.join("MSFT/income_statement_annual.csv").exists());
        assert_eq!(store.delete("IBM").unwrap(), 0);

        assert_eq!(store.delete_all().unwrap(), 4);
        assert!(!dir.0.join("TSCO.LON").exists());
        assert!(dir.0.join("MSFT/notes.csv").exists());
        assert!(dir.0.join("readme.txt").exists());
    }

    /// A symbol such as "../x" must not reach files outside the app's folder.
    #[test]
    fn unsafe_symbols_are_refused() {
        let store = ReportStore::new("unused".into());
        for symbol in ["", "..", "../x", "a/b", ".hidden", "a\\b"] {
            assert!(store.delete(symbol).is_err(), "{symbol}");
        }
    }
}
