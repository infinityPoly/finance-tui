//! Runs python/setup.sh when the Python that reads SEC reports is missing or
//! out of date, so that `cargo run` is all it takes.

use std::{fs, process::Command};

/// The Python packages that the SEC script needs, with their versions.
const REQUIREMENTS: &str = "python/requirements.txt";
/// A copy of the requirements, which setup.sh leaves when it has succeeded.
const INSTALLED: &str = "python/.env/installed.txt";

/// Cargo compiles and runs this file before it builds the app. A build script
/// talks to Cargo by printing lines that start with `cargo::`.
fn main() {
    // Cargo runs this again when one of these changes or is missing.
    for path in [REQUIREMENTS, "python/setup.sh", INSTALLED] {
        println!("cargo::rerun-if-changed={path}");
    }
    let wanted = fs::read(REQUIREMENTS).ok();
    if wanted.is_some() && wanted == fs::read(INSTALLED).ok() {
        return;
    }
    // While it is missing, every build tries again.
    let _ = fs::remove_file(INSTALLED);
    let problem = match Command::new("bash").arg("python/setup.sh").output() {
        Ok(output) if output.status.success() => return,
        Ok(output) => String::from_utf8_lossy(&output.stderr).into_owned(),
        Err(error) => error.to_string(),
    };
    // The rest of the app works without Python, so this does not stop the build.
    println!("cargo::warning=Python setup failed, so SEC reports will not load.");
    println!("cargo::warning=The next build tries again. The end of its output:");
    let lines: Vec<&str> = problem.lines().filter(|l| !l.trim().is_empty()).collect();
    for line in &lines[lines.len().saturating_sub(4)..] {
        println!("cargo::warning={line}");
    }
}
