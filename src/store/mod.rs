//! Everything the app keeps on disk.

pub mod export;
pub mod lists;
pub mod reports;
pub mod session;

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::Result;

/// The app's own folder for state, outside the project.
/// The dirs package knows where each system keeps such files. On Linux that is
/// `~/.local/state`.
pub fn state_dir() -> Option<PathBuf> {
    Some(
        dirs::state_dir()
            .or_else(dirs::data_local_dir)?
            .join("fred-tui"),
    )
}

/// Writes then renames, so a crash cannot leave a half-written file.
fn write_atomically(path: &Path, contents: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let temp = path.with_extension("tmp");
    fs::write(&temp, contents)?;
    fs::rename(&temp, path)?;
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use std::path::PathBuf;

    /// A temporary folder that is deleted afterwards.
    pub struct TempDir(pub PathBuf);

    impl TempDir {
        /// Makes a folder with this name and the number of this process, so
        /// that tests do not get in each other's way.
        pub fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("fred-tui-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    // Rust calls `drop` when a value goes out of scope, so tests need not clean
    // up.
    impl Drop for TempDir {
        /// Deletes the folder with all that is in it.
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
