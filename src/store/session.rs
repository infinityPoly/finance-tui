//! What the app remembers between runs.

use std::{fs, io::ErrorKind, path::Path};

use anyhow::Result;
// serde: `derive` makes these structs readable from and writable to JSON.
// `#[serde(default)]` fills in a field that an older file does not have.
use serde::{Deserialize, Serialize};

use super::write_atomically;
use crate::{
    api::{Symbol, fred::SeriesMeta},
    assumptions::Valuations,
    lists::Kind,
    plot::View,
    series::{Range, Scaling},
};

/// The first four fields are the FRED tab's. They came first, so they stay at
/// the top level and older session files still load.
/// This is all that is saved. Series data is downloaded again.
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
    /// Investment firms kept in the 13F tab.
    #[serde(default)]
    pub firms: Vec<Symbol>,
    /// What the user changed about the valuations of companies.
    #[serde(default)]
    pub valuations: Valuations,
}

/// Names of the lists that were last loaded into each tab, or saved from it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LoadedLists {
    fred: Option<String>,
    stocks: Option<String>,
    #[serde(default)]
    etfs: Option<String>,
    #[serde(default)]
    firms: Option<String>,
}

impl LoadedLists {
    /// The name of the list for a kind. `as_deref` lends the text instead of
    /// copying it.
    pub fn get(&self, kind: Kind) -> Option<&str> {
        match kind {
            Kind::Fred => self.fred.as_deref(),
            Kind::Stocks => self.stocks.as_deref(),
            Kind::Etfs => self.etfs.as_deref(),
            Kind::Firms => self.firms.as_deref(),
        }
    }

    /// Remembers the name of a list, or `None` when a tab no longer shows one.
    pub fn set(&mut self, kind: Kind, name: Option<String>) {
        match kind {
            Kind::Fred => self.fred = name,
            Kind::Stocks => self.stocks = name,
            Kind::Etfs => self.etfs = name,
            Kind::Firms => self.firms = name,
        }
    }
}

/// A plotted FRED series, and whether it is shown or hidden.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedSeries {
    pub meta: SeriesMeta,
    pub visible: bool,
}

/// What the Stocks tab plots, and how.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StocksSession {
    pub plotted: Vec<SavedStock>,
    pub range: Range,
    pub scaling: Scaling,
    pub view: View,
}

/// A plotted stock, and whether it is shown or hidden.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedStock {
    pub symbol: String,
    pub visible: bool,
}

/// `Ok(None)` when there is no saved session yet.
/// An `Err` means that the file is there but cannot be read.
pub fn load(path: &Path) -> Result<Option<Session>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    Ok(Some(serde_json::from_str(&text)?))
}

/// Writes the session as JSON with line breaks, so that people can read it too.
pub fn save(path: &Path, session: &Session) -> Result<()> {
    write_atomically(path, &serde_json::to_vec_pretty(session)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::TempDir;

    /// What is saved can be loaded again, and a damaged file is an error.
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
                etfs: None,
                firms: None,
            },
            firms: Vec::new(),
            valuations: {
                let mut valuations = Valuations::default();
                let input = crate::assumptions::Input::Return;
                valuations.set(&["IBM".into()], input, "8.5").unwrap();
                valuations
            },
        };
        save(&path, &session).unwrap();
        assert_eq!(load(&path).unwrap(), Some(session));
        fs::write(&path, "{ nope").unwrap();
        assert!(load(&path).is_err());
    }

    /// Files of the first version know nothing about stocks or lists.
    #[test]
    fn sessions_from_before_the_stock_tabs_still_load() {
        let old = r#"{"series": [{"meta": {"id": "GDP", "title": "GDP", "units": "B", "units_short": "B",
            "frequency_short": "Q"}, "visible": true}], "range": "Y10", "scaling": "Auto", "view": "Overlay", "tab": "Stocks"}"#;
        let session: Session = serde_json::from_str(old).unwrap();
        assert_eq!(session.series[0].meta.id, "GDP");
        assert!(session.stocks.is_none());
        assert_eq!(session.valuations, Valuations::default());
    }

    /// Fields that no longer exist are ignored.
    #[test]
    fn sessions_with_the_old_price_intervals_still_load() {
        let old = r#"{"plotted": [], "interval": "Weekly", "range": "Y5", "scaling": "Auto", "view": "Overlay"}"#;
        let session: StocksSession = serde_json::from_str(old).unwrap();
        assert_eq!(session.range, Range::Y5);
    }
}
