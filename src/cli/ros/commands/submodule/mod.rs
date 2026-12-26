//! `rbm submodule`: what a workspace registers below it, as `git submodule`
//! has it for a repository. `status` shows the tree; `add` registers a
//! directory that has an `rbm.toml` of its own, giving it one when it has
//! none; `remove` takes one out again. Nothing here touches systemd: what
//! changes is the file above, and `rbm apply` brings the machine in line
//! with it.

mod add;
mod remove;
mod status;

use std::path::{Path, PathBuf};

use crate::cli::args::{Options, SubmoduleCommand};
use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::config::Workspace;
use crate::cli::shell::Shell;

pub(super) fn run(
    command: Option<&SubmoduleCommand>,
    options: &Options,
    shell: &Shell,
) -> CliResult<()> {
    let workspace = super::selected(options, shell)?;
    match command {
        // Without a subcommand it is the one that only looks.
        None => status::run(shell, &workspace, &[], false),
        Some(SubmoduleCommand::Status { paths, json, .. }) => {
            status::run(shell, &workspace, paths, *json)
        }
        Some(SubmoduleCommand::Add { paths, .. }) => add::run(options, shell, workspace, paths),
        Some(SubmoduleCommand::Remove { paths, .. }) => {
            remove::run(options, shell, &workspace, paths)
        }
    }
}

/// What a workspace registers, each directory with what stands in it, as
/// `status --json` lists them.
pub(super) use status::{Registered, registered};

/// Whether two paths name the same directory below a workspace: `x`, `./x`
/// and `x/` are one, whichever way the file spells them.
pub(super) fn same_directory(first: &Path, second: &Path) -> bool {
    fn parts(path: &Path) -> Vec<std::path::Component<'_>> {
        path.components()
            .filter(|component| !matches!(component, std::path::Component::CurDir))
            .collect()
    }
    parts(first) == parts(second)
}

/// The error for a path that is not in the list of `workspace`, with what is.
pub(super) fn unknown(workspace: &Workspace, given: &str) -> CliError {
    let names: Vec<String> = workspace
        .file
        .submodules
        .iter()
        .map(|entry| entry.to_string_lossy().into_owned())
        .collect();
    let suggestion =
        crate::cli::completions::engine::matching::closest(names.iter().map(String::as_str), given)
            .map(|closest| format!("did you mean `{closest}`? "))
            .unwrap_or_default();
    let help = if names.is_empty() {
        format!("{suggestion}it registers none; `rbm submodule add PATH` registers one")
    } else {
        format!("{suggestion}the submodules are: {}", names.join(", "))
    };
    CliError::with_help(
        format!(
            "there is no submodule '{given}' in {} or below it",
            workspace.path.display()
        ),
        help,
    )
}

/// What stands in a directory a file registers, for what Tab offers with it.
pub(in crate::cli) fn told(directory: &Path) -> String {
    status::told(directory)
}

/// The directories below the workspace that a file of its own is looked for
/// in, nearest first.
pub(in crate::cli) fn below(workspace: &Workspace) -> Vec<PathBuf> {
    add::below(workspace)
}

#[cfg(test)]
mod tests;
