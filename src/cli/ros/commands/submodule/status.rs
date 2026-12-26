//! `rbm submodule status`: one line for every directory the workspace
//! registers, in the way of `git submodule status`: a marker, the path, and in
//! brackets what stands there. `-` marks a directory without an `rbm.toml`,
//! `!` one whose file cannot be read, and a space one that is a workspace.
//! What a registered workspace registers in turn follows below it, indented.
//! With `--json` the same directories come nested as they are registered, each
//! with what stands there.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::cli::error::CliResult;
use crate::cli::ros::config::{FILE_NAME, Workspace, stem};
use crate::cli::shell::{Shell, StatusStyle};

use super::unknown;

pub(super) fn run(
    shell: &Shell,
    workspace: &Workspace,
    requested: &[String],
    json: bool,
) -> CliResult<()> {
    if workspace.file.submodules.is_empty() {
        if let Some(filter) = requested.first() {
            return Err(unknown(workspace, filter));
        }
        if json {
            shell.result_json(&Tree {
                workspace: workspace.directory.clone(),
                file: workspace.path.clone(),
                submodules: Vec::new(),
            });
        } else {
            shell.result("No submodules registered");
        }
        return Ok(());
    }
    // A symlink can lead back up: every workspace is shown once.
    let mut seen = HashSet::from([workspace.key()]);
    let steps = selected(workspace, tree(workspace, "", 0, &mut seen), requested)?;
    if json {
        shell.result_json(&Tree {
            workspace: workspace.directory.clone(),
            file: workspace.path.clone(),
            submodules: nested(steps),
        });
    } else {
        for step in steps {
            let color = shell.result_color();
            let (marker, style) = step.held.marker();
            let marker = match style {
                StatusStyle::Success => marker.to_string(),
                StatusStyle::Warning => color.yellow_bold(marker),
                StatusStyle::Error => color.red_bold(marker),
                StatusStyle::Muted => color.dim(marker),
            };
            // As `git submodule status` writes it: the marker, the path, and
            // what there is to say of it in brackets.
            shell.result(format!(
                "{}{marker}{} ({})",
                " ".repeat(2 * step.depth),
                step.below,
                step.held.told()
            ));
        }
    }
    Ok(())
}

/// A registered directory, as one line of the tree.
#[derive(Debug)]
struct Step {
    /// How many files above the workspace register it, two spaces each.
    depth: usize,
    /// The entry as the file above it writes it.
    path: PathBuf,
    /// The same as a path from the workspace the command runs on.
    below: String,
    /// Where it is: the workspace above it, joined with the entry.
    directory: PathBuf,
    held: Held,
}

/// Every directory registered below `workspace`, `above` as its path from the
/// one the command runs on, in the order of the files, the ones below a
/// registered workspace after it.
fn tree(
    workspace: &Workspace,
    above: &str,
    depth: usize,
    seen: &mut HashSet<PathBuf>,
) -> Vec<Step> {
    let mut steps = Vec::new();
    for entry in &workspace.file.submodules {
        let path = entry.to_string_lossy().into_owned();
        let below = if above.is_empty() {
            path.clone()
        } else {
            format!("{above}/{path}")
        };
        let directory = workspace.directory.join(entry);
        let held = Held::of(&directory);
        // A symlink can lead back up: what a workspace registers is walked
        // once, however many files lead to it.
        let inner = match &held {
            Held::Workspace(registered) if seen.insert(registered.key()) => {
                Some((**registered).clone())
            }
            _ => None,
        };
        steps.push(Step {
            depth,
            path: entry.clone(),
            below: below.clone(),
            directory,
            held,
        });
        // What it registers in turn follows below it.
        if let Some(registered) = inner {
            steps.extend(tree(&registered, &below, depth + 1, seen));
        }
    }
    steps
}

/// The lines `requested` names, by their path from the workspace or by one
/// above it, and the lines down to them.
fn selected(workspace: &Workspace, steps: Vec<Step>, requested: &[String]) -> CliResult<Vec<Step>> {
    if requested.is_empty() {
        return Ok(steps);
    }
    if let Some(filter) = requested
        .iter()
        .find(|filter| !steps.iter().any(|step| within(&step.below, filter)))
    {
        return Err(unknown(workspace, filter));
    }
    let named: Vec<bool> = steps
        .iter()
        .map(|step| requested.iter().any(|filter| within(&step.below, filter)))
        .collect();
    // A line stays when it is named, or when one below it is.
    let keep: Vec<bool> = (0..steps.len())
        .map(|index| {
            named[index]
                || named[index + 1..]
                    .iter()
                    .zip(&steps[index + 1..])
                    .any(|(named, below)| *named && within(&below.below, &steps[index].below))
        })
        .collect();
    Ok(steps
        .into_iter()
        .zip(keep)
        .filter_map(|(step, keep)| keep.then_some(step))
        .collect())
}

/// Whether `filter` is `path` itself or a directory above it.
fn within(path: &str, filter: &str) -> bool {
    path == filter || path.starts_with(&format!("{filter}/"))
}

/// The tree as `--json` writes it: the workspace the command runs on, and the
/// directories it registers, each with what it registers in turn below it.
#[derive(Debug, Serialize)]
struct Tree {
    /// The directory of the workspace the command runs on.
    workspace: PathBuf,
    /// Its `rbm.toml`.
    file: PathBuf,
    submodules: Vec<Node>,
}

/// A registered directory as `--json` writes it.
#[derive(Debug, Serialize)]
struct Node {
    /// The entry as the file above it writes it.
    path: String,
    /// Where it is.
    directory: PathBuf,
    /// `workspace`, `missing` or `unreadable`.
    state: &'static str,
    /// Why its file cannot be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    /// The services of the workspace there, by name.
    #[serde(skip_serializing_if = "Option::is_none")]
    services: Option<Vec<String>>,
    /// What the workspace there registers, in turn.
    #[serde(skip_serializing_if = "Option::is_none")]
    submodules: Option<Vec<Node>>,
}

impl Node {
    fn of(step: Step) -> Self {
        let (state, error) = step.held.state();
        let services = match &step.held {
            Held::Workspace(workspace) => Some(
                workspace
                    .services()
                    .iter()
                    .map(|service| stem(&service.name).to_string())
                    .collect(),
            ),
            _ => None,
        };
        Self {
            path: step.path.to_string_lossy().into_owned(),
            directory: step.directory,
            state,
            error,
            services,
            submodules: None,
        }
    }
}

/// The lines of the tree, nested as the directories are: those below a
/// registered workspace come under it.
fn nested(steps: Vec<Step>) -> Vec<Node> {
    let mut steps = steps.into_iter().peekable();
    under(&mut steps, 0)
}

/// The lines of `depth` and below, out of `steps`, as far as they follow.
fn under(steps: &mut std::iter::Peekable<std::vec::IntoIter<Step>>, depth: usize) -> Vec<Node> {
    let mut nodes = Vec::new();
    while steps.peek().is_some_and(|step| step.depth >= depth) {
        let step = steps.next().expect("peeked");
        // A way down to a line keeps every line above it, so none is deeper
        // than the one before it allows.
        debug_assert_eq!(depth, step.depth);
        let mut node = Node::of(step);
        if node.services.is_some() {
            node.submodules = Some(under(steps, depth + 1));
        }
        nodes.push(node);
    }
    nodes
}

/// What stands in a directory a file registers.
#[derive(Debug)]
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

    /// What stands there, as `--json` names it: `workspace`, `missing` or
    /// `unreadable`, and in the last case why.
    fn state(&self) -> (&'static str, Option<String>) {
        match self {
            Self::Workspace(_) => ("workspace", None),
            Self::Missing => ("missing", None),
            Self::Unreadable(message) => ("unreadable", Some(message.clone())),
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

/// A directory a workspace registers, as `status --json` lists it under that
/// workspace.
#[derive(Debug, Serialize)]
pub(in crate::cli::ros::commands) struct Registered {
    /// The entry as the file writes it.
    path: String,
    /// Where it is: the workspace, joined with the entry.
    directory: PathBuf,
    /// `workspace`, `missing` or `unreadable`.
    state: &'static str,
    /// Why its file cannot be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// What stands in `path`, a directory the workspace in `above` registers.
pub(in crate::cli::ros::commands) fn registered(above: &Path, path: &Path) -> Registered {
    let directory = above.join(path);
    let (state, error) = Held::of(&directory).state();
    Registered {
        path: path.to_string_lossy().into_owned(),
        directory,
        state,
        error,
    }
}

/// What stands in a directory a file registers, for what Tab offers with it.
pub(in crate::cli) fn told(directory: &Path) -> String {
    Held::of(directory).told()
}
