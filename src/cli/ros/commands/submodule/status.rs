//! `rbm submodule status`: one line for every directory the workspace
//! registers, in the way of `git submodule status`: a marker, the path, and in
//! brackets what stands there. `-` marks a directory without an `rbm.toml`,
//! `!` one whose file cannot be read, and a space one that is a workspace.
//! What a registered workspace registers in turn follows below it, indented.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::cli::error::CliResult;
use crate::cli::ros::config::{FILE_NAME, Workspace, stem};
use crate::cli::shell::{Shell, StatusStyle};

use super::unknown;

pub(super) fn run(shell: &Shell, workspace: &Workspace, requested: &[String]) -> CliResult<()> {
    if workspace.file.submodules.is_empty() {
        if let Some(filter) = requested.first() {
            return Err(unknown(workspace, filter));
        }
        shell.result("No submodules registered");
        return Ok(());
    }
    let mut lines = Vec::new();
    // A symlink can lead back up: every workspace is shown once.
    let mut seen = HashSet::from([workspace.key()]);
    tree(workspace, "", 0, &mut seen, &mut lines);
    for line in selected(workspace, lines, requested)? {
        let color = shell.result_color();
        let marker = match line.style {
            StatusStyle::Success => line.marker.to_string(),
            StatusStyle::Warning => color.yellow_bold(line.marker),
            StatusStyle::Error => color.red_bold(line.marker),
            StatusStyle::Muted => color.dim(line.marker),
        };
        // As `git submodule status` writes it: the marker, the path, and what
        // there is to say of it in brackets.
        shell.result(format!(
            "{}{marker}{} ({})",
            " ".repeat(2 * line.depth),
            line.below,
            line.told
        ));
    }
    Ok(())
}

/// A registered directory, as one line of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Line {
    /// How many files above the workspace register it, two spaces each.
    depth: usize,
    marker: &'static str,
    style: StatusStyle,
    /// The entry as a path from the workspace the command runs on.
    below: String,
    /// What stands there.
    told: String,
}

/// Every directory registered below `workspace`, `above` as its path from the
/// one the command runs on, in the order of the files.
fn tree(
    workspace: &Workspace,
    above: &str,
    depth: usize,
    seen: &mut HashSet<PathBuf>,
    lines: &mut Vec<Line>,
) {
    for entry in &workspace.file.submodules {
        let path = entry.to_string_lossy().into_owned();
        let below = if above.is_empty() {
            path
        } else {
            format!("{above}/{path}")
        };
        let held = Held::of(&workspace.directory.join(entry));
        let (marker, style) = held.marker();
        lines.push(Line {
            depth,
            marker,
            style,
            below: below.clone(),
            told: held.told(),
        });
        if let Held::Workspace(registered) = &held
            && seen.insert(registered.key())
        {
            tree(registered, &below, depth + 1, seen, lines);
        }
    }
}

/// The lines `requested` names, by their path from the workspace or by one
/// above it, and the lines down to them.
fn selected(workspace: &Workspace, lines: Vec<Line>, requested: &[String]) -> CliResult<Vec<Line>> {
    if requested.is_empty() {
        return Ok(lines);
    }
    if let Some(filter) = requested
        .iter()
        .find(|filter| !lines.iter().any(|line| within(&line.below, filter)))
    {
        return Err(unknown(workspace, filter));
    }
    let named: Vec<bool> = lines
        .iter()
        .map(|line| requested.iter().any(|filter| within(&line.below, filter)))
        .collect();
    // A line stays when it is named, or when one below it is.
    let keep: Vec<bool> = (0..lines.len())
        .map(|index| {
            named[index]
                || named[index + 1..]
                    .iter()
                    .zip(&lines[index + 1..])
                    .any(|(named, below)| *named && within(&below.below, &lines[index].below))
        })
        .collect();
    Ok(lines
        .into_iter()
        .zip(keep)
        .filter_map(|(line, keep)| keep.then_some(line))
        .collect())
}

/// Whether `filter` is `path` itself or a directory above it.
fn within(path: &str, filter: &str) -> bool {
    path == filter || path.starts_with(&format!("{filter}/"))
}

/// What stands in a directory a file registers.
enum Held {
    Workspace(Box<Workspace>),
    Missing,
    Unreadable(String),
}

impl Held {
    fn of(directory: &Path) -> Self {
        let file = directory.join(FILE_NAME);
        if !file.is_file() {
            return Self::Missing;
        }
        match Workspace::open(&file) {
            Ok(workspace) => Self::Workspace(Box::new(workspace)),
            Err(error) => Self::Unreadable(error.message()),
        }
    }

    /// The markers of `git submodule status`: `-` for what is not there, `!`
    /// for what cannot be read.
    fn marker(&self) -> (&'static str, StatusStyle) {
        match self {
            Self::Workspace(_) => (" ", StatusStyle::Success),
            Self::Missing => ("-", StatusStyle::Warning),
            Self::Unreadable(_) => ("!", StatusStyle::Error),
        }
    }

    /// What tells it apart: the services it has, or what is wrong with it.
    fn told(&self) -> String {
        match self {
            Self::Workspace(workspace) if workspace.services().is_empty() => "no services".into(),
            Self::Workspace(workspace) => workspace
                .services()
                .iter()
                .map(|service| stem(&service.name))
                .collect::<Vec<_>>()
                .join(", "),
            Self::Missing => format!("no {FILE_NAME}"),
            Self::Unreadable(message) => format!("cannot be read: {message}"),
        }
    }
}

/// What stands in a directory a file registers, for what Tab offers with it.
pub(in crate::cli) fn told(directory: &Path) -> String {
    Held::of(directory).told()
}
