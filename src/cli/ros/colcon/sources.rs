//! The packages in the sources of a workspace, found the way colcon finds them
//! before a build: a `package.xml` names a package, a `setup.py` with none
//! above it a Python one, and a directory with a `COLCON_IGNORE` is left out.
//! A package is not crawled into, and neither is a directory that starts with
//! a dot.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// The files that keep colcon out of a directory.
const IGNORED: [&str; 3] = ["COLCON_IGNORE", "AMENT_IGNORE", "CATKIN_IGNORE"];

/// Every package below `directory`, by name, in alphabetical order. Symlinks
/// are followed, each directory once.
pub fn packages(directory: &Path) -> Vec<String> {
    let mut found = Vec::new();
    crawl(directory, &mut HashSet::new(), &mut found);
    found.sort();
    found.dedup();
    found
}

fn crawl(directory: &Path, seen: &mut HashSet<PathBuf>, found: &mut Vec<String>) {
    // As the filesystem resolves it, so that a symlink back up ends here.
    let real = std::fs::canonicalize(directory).unwrap_or_else(|_| directory.to_path_buf());
    if !seen.insert(real) {
        return;
    }
    if IGNORED.iter().any(|marker| directory.join(marker).exists()) {
        return;
    }
    if let Some(name) = identified(directory) {
        found.push(name);
        return;
    }
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut below: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_dir()
                && path
                    .file_name()
                    .is_none_or(|name| !name.to_string_lossy().starts_with('.'))
        })
        .collect();
    below.sort();
    for directory in below {
        crawl(&directory, seen, found);
    }
}

/// The name of the package in `directory`, when there is one.
fn identified(directory: &Path) -> Option<String> {
    if let Ok(text) = std::fs::read_to_string(directory.join("package.xml"))
        && let Some(name) = package_name(&text)
    {
        return Some(name);
    }
    // A Python package by `setup.py` alone: colcon asks the file itself, so
    // the name is read from the two places it is written.
    if directory.join("setup.py").is_file() {
        return python_name(directory);
    }
    None
}

/// The name inside a `package.xml`, wherever in the file it is written.
pub fn package_name(text: &str) -> Option<String> {
    let start = text.find("<name>")? + "<name>".len();
    let end = start + text[start..].find("</name>")?;
    Some(text[start..end].trim().to_string())
}

/// The name of a Python package: what `setup.cfg` says, else the first `name`
/// that `setup.py` passes to `setup()`.
fn python_name(directory: &Path) -> Option<String> {
    let text = std::fs::read_to_string(directory.join("setup.cfg")).unwrap_or_default();
    if let Some(name) = text
        .lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("name"))
        .map(|rest| rest.trim_start_matches([' ', '=']).trim())
        .filter(|name| !name.is_empty())
    {
        return Some(name.to_string());
    }
    let text = std::fs::read_to_string(directory.join("setup.py")).ok()?;
    let quoted = |line: &str| {
        let line = line.trim();
        let rest = line.strip_prefix("name")?.trim_start();
        let rest = rest.strip_prefix('=')?.trim_start();
        let quote = rest.chars().next()?;
        if !matches!(quote, '\'' | '"') {
            return None;
        }
        let inner = &rest[1..];
        let end = inner.find(quote)?;
        Some(inner[..end].to_string())
    };
    text.lines()
        .find_map(quoted)
        .filter(|name| !name.is_empty())
}
