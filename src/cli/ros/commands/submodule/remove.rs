//! `rbm submodule remove`: taking a directory out of the `submodules` of the
//! file above, as `git submodule deinit` unregisters one. Nothing is
//! uninstalled: the units of that workspace stay, and `sudo rbm uninstall`
//! run in its directory removes them.

use std::path::{Path, PathBuf};

use crate::cli::args::Options;
use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::config::edit;
use crate::cli::ros::config::{FILE_NAME, Workspace};
use crate::cli::ros::terminal::prompt::Prompts;
use crate::cli::shell::Shell;

use super::{same_directory, unknown};

/// What is said of the services of what was unregistered.
const UNITS: &str =
    "Their units stay installed: `sudo rbm uninstall` in their directories removes them";

pub(super) fn run(
    options: &Options,
    shell: &Shell,
    workspace: &Workspace,
    paths: &[String],
) -> CliResult<()> {
    // What was named, each once.
    let mut entries: Vec<PathBuf> = Vec::new();
    for path in paths {
        let entry = entry_of(workspace, path)?;
        if !entries.contains(&entry) {
            entries.push(entry);
        }
    }
    let keeps_units = entries
        .iter()
        .any(|entry| has_services(&workspace.directory.join(entry)));
    let named: Vec<String> = entries
        .iter()
        .map(|entry| entry.to_string_lossy().into_owned())
        .collect();
    let question = if keeps_units {
        format!("Unregister {}? {UNITS}", named.join(", "))
    } else {
        format!("Unregister {}?", named.join(", "))
    };
    // Before the question: as root, it would be asked for again.
    super::super::require_writable(options, shell, &workspace.path)?;
    if !Prompts::new(shell, options.force, options.dry_run).yes_no(&question, true)? {
        shell.note("nothing was removed");
        return Ok(());
    }
    if options.dry_run {
        for name in &named {
            shell.status(
                "Planned",
                format!("unregister {name} from {}", workspace.path.display()),
            );
        }
        return Ok(());
    }
    for entry in &entries {
        edit::unregister_submodule(&workspace.path, &entry.to_string_lossy())
            .map_err(|error| CliError::failure(error.to_string()))?;
        shell.status(
            "Unregistered",
            format!("{} from {}", entry.display(), workspace.path.display()),
        );
    }
    if keeps_units {
        shell.note(UNITS);
    }
    Ok(())
}

/// The entry of the file's list that `given` names: as the file writes it, as
/// the directory of the file in it, or by where it is.
pub(super) fn entry_of(workspace: &Workspace, given: &str) -> CliResult<PathBuf> {
    let wanted = Path::new(given);
    // `perception/rbm.toml` names the directory of the file.
    let directory = wanted
        .file_name()
        .is_some_and(|name| name == FILE_NAME)
        .then(|| {
            wanted
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
                .to_path_buf()
        });
    let written = workspace.file.submodules.iter().find(|entry| {
        same_directory(entry, wanted)
            || directory
                .as_ref()
                .is_some_and(|directory| same_directory(entry, directory))
    });
    if let Some(entry) = written {
        return Ok(entry.clone());
    }
    // By where it is: from anywhere, by any way there.
    let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let target = real(directory.as_deref().unwrap_or(wanted));
    workspace
        .file
        .submodules
        .iter()
        .find(|entry| real(&workspace.directory.join(entry)) == target)
        .cloned()
        .ok_or_else(|| unknown(workspace, given))
}

/// Whether a registered directory has services, whose units stay on the
/// machine when it is unregistered.
fn has_services(directory: &Path) -> bool {
    let file = directory.join(FILE_NAME);
    file.is_file() && Workspace::open(&file).is_ok_and(|workspace| !workspace.services().is_empty())
}
