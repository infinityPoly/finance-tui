//! CSV export of plotted series.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

// anyhow: `with_context` adds a message to an error, here the name of the file.
use anyhow::{Context, Result};

use crate::{api::fred::SeriesMeta, series::Point};

/// Writes a new timestamped file in `dir` and returns its path.
pub fn export_csv(
    dir: &Path,
    timestamp: &str,
    series: &[(&SeriesMeta, &[Point])],
) -> Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let path = dir.join(format!("fred-{timestamp}.csv"));
    let file =
        fs::File::create_new(&path).with_context(|| format!("cannot create {}", path.display()))?;
    write_csv(file, series)?;
    Ok(path)
}

/// Writes a line for each value of each series. `impl Write` is anything that
/// takes bytes: a file in the app, and memory in the test.
///
/// The csv package puts quotes around text with commas in it.
fn write_csv(out: impl Write, series: &[(&SeriesMeta, &[Point])]) -> Result<()> {
    let mut csv = csv::Writer::from_writer(out);
    csv.write_record(["date", "series_id", "units", "value"])?;
    for (meta, points) in series {
        for p in *points {
            csv.write_record([
                &p.date.to_string(),
                &meta.id,
                &meta.units,
                &p.value.to_string(),
            ])?;
        }
    }
    csv.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up series with a comma in its units.
    fn meta() -> SeriesMeta {
        SeriesMeta {
            id: "X".into(),
            title: "Example".into(),
            units: "Dollars, Annual".into(),
            units_short: "$".into(),
            frequency_short: "M".into(),
        }
    }

    /// The comma in the units must not start a new column.
    #[test]
    fn csv_quotes_units() {
        let points = [Point {
            date: "2020-01-01".parse().unwrap(),
            value: 1.25,
        }];
        let mut out = Vec::new();
        write_csv(&mut out, &[(&meta(), &points)]).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "date,series_id,units,value\n2020-01-01,X,\"Dollars, Annual\",1.25\n"
        );
    }
}
