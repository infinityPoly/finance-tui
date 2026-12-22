//! Counts Alpha Vantage requests per day, as the free plan limits them.

use std::path::PathBuf;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use super::write_atomically;

#[derive(Default, Serialize, Deserialize)]
struct Day {
    date: NaiveDate,
    count: u32,
}

/// Knows only about requests made by this app.
#[derive(Default)]
pub struct Usage {
    path: Option<PathBuf>,
    day: Day,
}

impl Usage {
    pub fn load(path: Option<PathBuf>) -> Self {
        let day = path
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self { path, day }
    }

    pub fn count(&self, today: NaiveDate) -> u32 {
        if self.day.date == today {
            self.day.count
        } else {
            0
        }
    }

    pub fn add(&mut self, today: NaiveDate) {
        self.day = Day {
            date: today,
            count: self.count(today) + 1,
        };
        // The counter is only a guide, so failing to save it is not worth an error.
        if let (Some(path), Ok(json)) = (&self.path, serde_json::to_vec(&self.day)) {
            let _ = write_atomically(path, &json);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::TempDir;

    #[test]
    fn counts_restart_each_day() {
        let dir = TempDir::new("usage");
        let path = Some(dir.0.join("usage.json"));
        let (monday, tuesday) = ("2026-12-21".parse().unwrap(), "2026-12-22".parse().unwrap());
        let mut usage = Usage::load(path.clone());
        usage.add(monday);
        usage.add(monday);
        let mut usage = Usage::load(path);
        assert_eq!(usage.count(monday), 2);
        assert_eq!(usage.count(tuesday), 0);
        usage.add(tuesday);
        assert_eq!(usage.count(tuesday), 1);
    }
}
