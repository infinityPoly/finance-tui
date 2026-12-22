//! Saved session and CSV export.

use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::{
    app::View,
    fred::SeriesMeta,
    series::{Point, Range, Scaling},
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub series: Vec<SavedSeries>,
    pub range: Range,
    pub scaling: Scaling,
    pub view: View,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedSeries {
    pub meta: SeriesMeta,
    pub visible: bool,
}

pub fn session_path() -> Option<PathBuf> {
    let dir = dirs::state_dir().or_else(dirs::data_local_dir)?;
    Some(dir.join("fred-tui").join("session.json"))
}

/// `Ok(None)` when there is no saved session yet.
pub fn load_session(path: &Path) -> Result<Option<Session>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    Ok(Some(serde_json::from_str(&text)?))
}

pub fn save_session(path: &Path, session: &Session) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    // Write then rename, so a crash cannot leave a half-written file.
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, serde_json::to_string_pretty(session)?)?;
    fs::rename(&temp, path)?;
    Ok(())
}

/// Writes a new timestamped file in `dir` and returns its path.
pub fn export_csv(dir: &Path, timestamp: &str, series: &[(&SeriesMeta, &[Point])]) -> Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let path = dir.join(format!("fred-{timestamp}.csv"));
    let file = fs::File::create_new(&path).with_context(|| format!("cannot create {}", path.display()))?;
    write_csv(file, series)?;
    Ok(path)
}

fn write_csv(out: impl Write, series: &[(&SeriesMeta, &[Point])]) -> Result<()> {
    let mut csv = csv::Writer::from_writer(out);
    csv.write_record(["date", "series_id", "units", "value"])?;
    for (meta, points) in series {
        for p in *points {
            csv.write_record([&p.date.to_string(), &meta.id, &meta.units, &p.value.to_string()])?;
        }
    }
    csv.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta() -> SeriesMeta {
        SeriesMeta {
            id: "X".into(),
            title: "Example".into(),
            units: "Dollars, Annual".into(),
            units_short: "$".into(),
            frequency_short: "M".into(),
        }
    }

    #[test]
    fn session_round_trip_and_corrupt_file() {
        let dir = std::env::temp_dir().join(format!("fred-tui-test-{}", std::process::id()));
        let path = dir.join("nested").join("session.json");
        assert!(load_session(&path).unwrap().is_none());
        let session = Session {
            series: vec![SavedSeries { meta: meta(), visible: false }],
            range: Range::Y5,
            scaling: Scaling::MinMax,
            view: View::Separate,
        };
        save_session(&path, &session).unwrap();
        assert_eq!(load_session(&path).unwrap(), Some(session));
        fs::write(&path, "{ nope").unwrap();
        assert!(load_session(&path).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn csv_quotes_units() {
        let points = [Point { date: "2020-01-01".parse().unwrap(), value: 1.25 }];
        let mut out = Vec::new();
        write_csv(&mut out, &[(&meta(), &points)]).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "date,series_id,units,value\n2020-01-01,X,\"Dollars, Annual\",1.25\n"
        );
    }
}
