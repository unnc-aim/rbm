//! `rbm submodule add`: registering a directory below the workspace that has
//! an `rbm.toml` of its own, as `git submodule add` registers a repository
//! checked out below the superproject. The directory is there already; what is
//! written is the file above. One without an `rbm.toml` gets one, as `rbm
//! init` writes it there. With nothing named, the directories below that have
//! a file and are not registered yet are offered.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use crate::cli::args::Options;
use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::commands::init;
use crate::cli::ros::config::edit;
use crate::cli::ros::config::{FILE_NAME, Workspace};
use crate::cli::ros::terminal::prompt::{self, Prompts};
use crate::cli::shell::Shell;

use super::{same_directory, told};

/// How far below the workspace a directory with a file of its own is looked
/// for, and how many are looked at.
const DEPTH: usize = 5;
const LOOKED_AT: usize = 4096;

/// What a workspace builds into holds no workspace of its own; nor does what
/// is hidden.
const BUILT: [&str; 4] = ["build", "install", "log", "devel"];

/// A directory on its way into the file above.
struct Planned {
    directory: PathBuf,
    /// How the file above will name it.
    entry: String,
    /// Whether it has an `rbm.toml` already.
    file: bool,
}

pub(super) fn run(
    options: &Options,
    shell: &Shell,
    workspace: Workspace,
    paths: &[String],
) -> CliResult<()> {
    // Before the first question: as root, it would be asked for again.
    super::super::require_writable(options, shell, &workspace.path)?;
    let directories = if paths.is_empty() {
        // Nothing left below that has a file: that is said, and nothing asked.
        let Some(picked) = choose(shell, &workspace)? else {
            shell.note(format!(
                "every directory below {} with an {FILE_NAME} of its own is registered",
                workspace.directory.display()
            ));
            return Ok(());
        };
        picked
    } else {
        paths
            .iter()
            .map(|path| directory(path, &workspace))
            .collect::<CliResult<Vec<_>>>()?
    };
    let mut plan = Vec::new();
    for directory in directories {
        let entry = entry_of(&directory, &workspace)?;
        if workspace
            .file
            .submodules
            .iter()
            .any(|registered| same_directory(registered, Path::new(&entry)))
        {
            shell.status(
                "Registered",
                format!("{entry} in {} already", workspace.path.display()),
            );
            continue;
        }
        plan.push(Planned {
            file: directory.join(FILE_NAME).is_file(),
            directory,
            entry,
        });
    }

    // One without a file gets it, as `rbm init` writes it there with
    // everything said, when agreed; the others are registered all the same.
    let bare: Vec<&Planned> = plan.iter().filter(|planned| !planned.file).collect();
    for planned in &bare {
        super::super::require_writable(options, shell, &planned.directory.join(FILE_NAME))?;
    }
    if !bare.is_empty()
        && !Prompts::new(shell, options.force, options.dry_run).yes_no(&question(&bare), true)?
    {
        plan.retain(|planned| planned.file);
    }
    if plan.is_empty() {
        shell.note("nothing to register");
        return Ok(());
    }
    let fresh = plan.iter().any(|planned| !planned.file);
    if options.dry_run {
        for planned in plan.iter().filter(|planned| !planned.file) {
            init::create(&to_write(options, planned), false, shell)?;
        }
        for planned in &plan {
            shell.status(
                "Planned",
                format!("register {} in {}", planned.entry, workspace.path.display()),
            );
        }
        return Ok(());
    }
    for planned in &plan {
        if !planned.file {
            init::create(&to_write(options, planned), false, shell)?;
        }
        edit::register_submodule(&workspace.path, &planned.entry)
            .map_err(|error| CliError::failure(error.to_string()))?;
        shell.status(
            "Registered",
            format!("{} in {}", planned.entry, workspace.path.display()),
        );
    }
    if fresh {
        shell.note("`rbm add` in a new one gives it services, which `rbm apply` here starts");
    } else {
        shell.note("`rbm apply` here brings their services online");
    }
    Ok(())
}

/// The options as `rbm init` takes them to write the file of a directory
/// without one.
fn to_write(options: &Options, planned: &Planned) -> Options {
    Options {
        config: Some(planned.directory.join(FILE_NAME)),
        ..options.clone()
    }
}

/// The question about a directory with no file of its own.
fn question(bare: &[&Planned]) -> String {
    if let [one] = bare {
        return format!("No {FILE_NAME} in {}; write one there?", one.entry);
    }
    let names = bare
        .iter()
        .map(|planned| planned.entry.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    format!("No {FILE_NAME} in {names}; write one in each?")
}

/// The directory a path names: below the workspace, given as that directory
/// or as the file in it.
fn directory(given: &str, workspace: &Workspace) -> CliResult<PathBuf> {
    let path = Path::new(given);
    let path = if path.file_name().is_some_and(|name| name == FILE_NAME) {
        path.parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .to_path_buf()
    } else {
        path.to_path_buf()
    };
    let real = std::fs::canonicalize(&path)
        .map_err(|_| CliError::failure(format!("{} does not exist", path.display())))?;
    if !real.is_dir() {
        return Err(CliError::failure(format!(
            "{} is not a directory",
            path.display()
        )));
    }
    let help = "a submodule is a directory below the workspace, with an rbm.toml of its own";
    if real == workspace.directory {
        return Err(CliError::with_help(
            format!("{} is this workspace itself", path.display()),
            help,
        ));
    }
    if !real.starts_with(&workspace.directory) {
        return Err(CliError::with_help(
            format!(
                "{} is not below {}",
                path.display(),
                workspace.directory.display()
            ),
            help,
        ));
    }
    Ok(real)
}

/// A directory below the workspace as the file above names it.
fn entry_of(directory: &Path, workspace: &Workspace) -> CliResult<String> {
    directory
        .strip_prefix(&workspace.directory)
        .map(|relative| relative.to_string_lossy().into_owned())
        .map_err(|_| {
            CliError::failure(format!(
                "{} is not below {}",
                directory.display(),
                workspace.directory.display()
            ))
        })
}

/// What is picked from the directories below the workspace that have an
/// `rbm.toml` and are not registered yet; `None` when there is none to offer.
fn choose(shell: &Shell, workspace: &Workspace) -> CliResult<Option<Vec<PathBuf>>> {
    let mut found = Vec::new();
    let taken = taken(workspace)?;
    for directory in below(workspace) {
        if directory.join(FILE_NAME).is_file() && !taken.contains(&real(&directory)) {
            found.push(directory);
        }
    }
    if found.is_empty() {
        return Ok(None);
    }
    let shown: Vec<String> = found
        .iter()
        .map(|directory| {
            format!(
                "{} ({})",
                entry_of(directory, workspace).unwrap_or_default(),
                told(directory)
            )
        })
        .collect();
    let shown: Vec<&str> = shown.iter().map(String::as_str).collect();
    Ok(Some(
        prompt::or_cancel(prompt::select_many(
            shell,
            "Directories to register",
            &shown,
            &[],
        ))?
        .into_iter()
        .filter_map(|index| found.get(index).cloned())
        .collect(),
    ))
}

/// The directories registered anywhere below the workspace, whether they have
/// a file or not.
fn taken(workspace: &Workspace) -> CliResult<Vec<PathBuf>> {
    let mut notes = Vec::new();
    let tree = workspace.tree(&mut notes)?;
    let mut taken: Vec<PathBuf> = tree.iter().map(|member| member.directory.clone()).collect();
    taken.extend(tree.iter().flat_map(|member| {
        member
            .file
            .submodules
            .iter()
            .map(|entry| real(&member.directory.join(entry)))
    }));
    Ok(taken)
}

/// The directories below the workspace, nearest first, as far as a file of its
/// own is looked for: what a workspace builds into is left out, and what is
/// hidden.
pub(in crate::cli) fn below(workspace: &Workspace) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut queue = VecDeque::from([(workspace.directory.clone(), 0)]);
    while let Some((directory, depth)) = queue.pop_front() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        // In the order the names have, whatever the filesystem says.
        let mut entries: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        entries.sort();
        for path in entries {
            if found.len() + queue.len() >= LOOKED_AT {
                return found;
            }
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            if name.starts_with('.') || BUILT.contains(&name.as_str()) || !path.is_dir() {
                continue;
            }
            if depth + 1 < DEPTH {
                queue.push_back((path.clone(), depth + 1));
            }
            found.push(path);
        }
    }
    found
}

/// A path as the filesystem has it, whatever symlinks are on the way.
fn real(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}
