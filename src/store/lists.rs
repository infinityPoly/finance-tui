//! All lists: those that come with the app, and the user's own in a file.

use std::{fs, io::ErrorKind, path::PathBuf};

// anyhow: `bail!` returns an error with a message, `context` adds one to an
// error.
use anyhow::{Context, Result, bail};

use super::write_atomically;
use crate::lists::{List, premade};

/// All lists the user can choose from.
pub struct Library {
    path: Option<PathBuf>,
    premade: Vec<List>,
    /// A list with the name of a premade one is shown in its place.
    own: Vec<List>,
    /// Why the file could not be read. It is then left alone.
    pub problem: Option<String>,
}

impl Library {
    /// Reads the user's lists. No file yet is fine, and means no lists. For any
    /// other problem the app goes on with only the premade ones.
    pub fn open(path: Option<PathBuf>) -> Self {
        let read = || -> Result<Vec<List>> {
            let Some(path) = &path else {
                return Ok(Vec::new());
            };
            match fs::read_to_string(path) {
                Ok(text) => serde_json::from_str(&text).with_context(|| path.display().to_string()),
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
                Err(e) => Err(e).with_context(|| path.display().to_string()),
            }
        };
        let (own, problem) = match read() {
            Ok(own) => (own, None),
            Err(error) => (Vec::new(), Some(format!("{error:#}"))),
        };
        Self {
            path,
            premade: premade(),
            own,
            problem,
        }
    }

    /// Premade lists first, then the others in the order they were made.
    pub fn all(&self) -> Vec<&List> {
        let first = self
            .premade
            .iter()
            .map(|p| self.own.iter().find(|l| l.is_called(&p.name)).unwrap_or(p));
        let others = self.own.iter().filter(|l| !self.is_premade(&l.name));
        first.chain(others).collect()
    }

    /// The list with this name.
    pub fn find(&self, name: &str) -> Option<&List> {
        self.all().into_iter().find(|l| l.is_called(name))
    }

    /// Whether a list with this name comes with the app.
    pub fn is_premade(&self, name: &str) -> bool {
        self.premade.iter().any(|l| l.is_called(name))
    }

    /// Whether the user made or changed the list with this name.
    pub fn is_own(&self, name: &str) -> bool {
        self.own.iter().any(|l| l.is_called(name))
    }

    /// Adds a list, or replaces the one with its name.
    pub fn save(&mut self, list: List) -> Result<()> {
        let mut own = self.own.clone();
        match own.iter_mut().find(|l| l.is_called(&list.name)) {
            Some(old) => *old = list,
            None => own.push(list),
        }
        self.write(own)
    }

    /// Deletes the user's list with this name. A premade one it replaced
    /// comes back.
    pub fn delete(&mut self, name: &str) -> Result<()> {
        let mut own = self.own.clone();
        own.retain(|l| !l.is_called(name));
        self.write(own)
    }

    /// Changes the lists in memory only once they are safely in the file.
    fn write(&mut self, own: Vec<List>) -> Result<()> {
        if let Some(problem) = &self.problem {
            bail!("your lists could not be read, so they are not overwritten ({problem})");
        }
        let path = self.path.as_ref().context("there is no folder for them")?;
        write_atomically(path, &serde_json::to_vec_pretty(&own)?)?;
        self.own = own;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::TempDir;

    /// Saves, overwrites and deletes lists, and opens the file again in
    /// between.
    #[test]
    fn own_lists_are_kept_and_premade_ones_come_back() {
        let dir = TempDir::new("lists");
        let path = Some(dir.0.join("lists.json"));
        let mut library = Library::open(path.clone());
        let premade = library.all().len();
        let mut list = library.all()[0].clone();
        list.description = "Mine".into();
        library.save(list.clone()).unwrap();
        list.name = "Another".into();
        library.save(list.clone()).unwrap();
        list.name = "another".into(); // the same one
        library.save(list).unwrap();

        let mut library = Library::open(path);
        let names: Vec<_> = library.all().iter().map(|l| l.name.clone()).collect();
        assert_eq!(names.len(), premade + 1);
        assert_eq!(names.last().unwrap(), "another");
        assert_eq!(library.all()[0].description, "Mine");
        library.delete(&names[0]).unwrap();
        assert_ne!(library.all()[0].description, "Mine");
        assert!(!library.is_own(&names[0]) && library.is_own("ANOTHER"));
    }

    /// A damaged file may still hold lists that can be rescued by hand.
    #[test]
    fn an_unreadable_file_is_not_overwritten() {
        let dir = TempDir::new("bad_lists");
        let path = dir.0.join("lists.json");
        fs::write(&path, "[{ nope").unwrap();
        let mut library = Library::open(Some(path.clone()));
        assert!(library.problem.is_some());
        let list = library.all()[0].clone();
        assert!(library.save(list).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "[{ nope");
    }
}
