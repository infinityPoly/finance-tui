//! What the app remembers between runs.

use std::{fs, io::ErrorKind, path::Path};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::write_atomically;
use crate::{
    api::{Symbol, fred::SeriesMeta},
    lists::Kind,
    plot::View,
    series::{Range, Scaling},
};

/// The first four fields are the FRED tab's. They came first, so they stay at
/// the top level and older session files still load.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub series: Vec<SavedSeries>,
    pub range: Range,
    pub scaling: Scaling,
    pub view: View,
    #[serde(default)]
    pub symbols: Vec<Symbol>,
    #[serde(default)]
    pub stocks: Option<StocksSession>,
    /// Symbols picked for comparison in the Fundamentals tab.
    #[serde(default)]
    pub compared: Vec<String>,
    #[serde(default)]
    pub lists: LoadedLists,
}

/// Names of the lists that were last loaded into each tab, or saved from it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LoadedLists {
    fred: Option<String>,
    stocks: Option<String>,
}

impl LoadedLists {
    pub fn get(&self, kind: Kind) -> Option<&str> {
        match kind {
            Kind::Fred => self.fred.as_deref(),
            Kind::Stocks => self.stocks.as_deref(),
        }
    }

    pub fn set(&mut self, kind: Kind, name: Option<String>) {
        match kind {
            Kind::Fred => self.fred = name,
            Kind::Stocks => self.stocks = name,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedSeries {
    pub meta: SeriesMeta,
    pub visible: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StocksSession {
    pub plotted: Vec<SavedStock>,
    pub range: Range,
    pub scaling: Scaling,
    pub view: View,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedStock {
    pub symbol: String,
    pub visible: bool,
}

/// `Ok(None)` when there is no saved session yet.
pub fn load(path: &Path) -> Result<Option<Session>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    Ok(Some(serde_json::from_str(&text)?))
}

pub fn save(path: &Path, session: &Session) -> Result<()> {
    write_atomically(path, &serde_json::to_vec_pretty(session)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::TempDir;

    #[test]
    fn round_trip_and_corrupt_file() {
        let dir = TempDir::new("session");
        let path = dir.0.join("nested").join("session.json");
        assert!(load(&path).unwrap().is_none());
        let session = Session {
            series: Vec::new(),
            range: Range::Y5,
            scaling: Scaling::MinMax,
            view: View::Separate,
            symbols: Vec::new(),
            stocks: Some(StocksSession {
                plotted: vec![SavedStock {
                    symbol: "IBM".into(),
                    visible: false,
                }],
                range: Range::Max,
                scaling: Scaling::Auto,
                view: View::Overlay,
            }),
            compared: vec!["IBM".into()],
            lists: LoadedLists {
                fred: Some("Bonds".into()),
                stocks: None,
            },
        };
        save(&path, &session).unwrap();
        assert_eq!(load(&path).unwrap(), Some(session));
        fs::write(&path, "{ nope").unwrap();
        assert!(load(&path).is_err());
    }

    #[test]
    fn sessions_from_before_the_stock_tabs_still_load() {
        let old = r#"{"series": [{"meta": {"id": "GDP", "title": "GDP", "units": "B", "units_short": "B",
            "frequency_short": "Q"}, "visible": true}], "range": "Y10", "scaling": "Auto", "view": "Overlay", "tab": "Stocks"}"#;
        let session: Session = serde_json::from_str(old).unwrap();
        assert_eq!(session.series[0].meta.id, "GDP");
        assert!(session.stocks.is_none());
    }

    #[test]
    fn sessions_with_the_old_price_intervals_still_load() {
        let old = r#"{"plotted": [], "interval": "Weekly", "range": "Y5", "scaling": "Auto", "view": "Overlay"}"#;
        let session: StocksSession = serde_json::from_str(old).unwrap();
        assert_eq!(session.range, Range::Y5);
    }
}
