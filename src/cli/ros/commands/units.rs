//! The commands that put the unit files of a workspace on the machine, bring
//! systemd in line with them, and take them down again: `install`, `apply`,
//! `update`, `uninstall` and `prune`.

use std::path::PathBuf;

use crate::cli::args::Options;
use crate::cli::error::CliResult;
use crate::cli::ros::deploy::{self, registry::Registry};
use crate::cli::shell::Shell;

use super::{changing, machine_directories, require_root, session};

/// `install`: the unit files written, nothing started.
pub(super) fn install(options: &Options, shell: &Shell) -> CliResult<()> {
    changing(options, shell, "install", |session, family| {
        let installed = deploy::install(session, &deploy::units(&family.tree))?;
        if session.systemd.is_dry_run() {
            return Ok(());
        }
        let count = installed.units.len();
        session.shell.status(
            "Finished",
            format!(
                "{count} unit file{} in place, none started yet; `rbm apply` starts {}",
                if count == 1 { "" } else { "s" },
                if count == 1 { "it" } else { "them" }
            ),
        );
        Ok(())
    })
}

/// `apply`: the unit files written, then every service brought up the way the
/// file says.
pub(super) fn apply(options: &Options, shell: &Shell) -> CliResult<()> {
    changing(options, shell, "apply", |session, family| {
        deploy::apply(session, &deploy::units(&family.tree))
    })
}

/// `update`: what was deployed before is stopped, what the file no longer has
/// is removed, and the rest is applied.
pub(super) fn update(options: &Options, shell: &Shell) -> CliResult<()> {
    changing(options, shell, "update", deploy::update)
}

/// `uninstall`: the services stopped, disabled and removed.
pub(super) fn uninstall(options: &Options, shell: &Shell) -> CliResult<()> {
    changing(options, shell, "uninstall", |session, family| {
        let units = deploy::units(&family.tree);
        let own: usize = family
            .tree
            .first()
            .map_or(0, |workspace| workspace.services().len());
        // From the workspace that registers them, the submodules are asked
        // about: from inside one, it is the only one on the command line.
        let units = if family.tree.len() > 1 && units.len() > own {
            let (workspaces, services) = (family.tree.len() - 1, units.len() - own);
            session.shell.note(format!(
                "this workspace registers {workspaces} submodule{}, with {services} service{}",
                if workspaces == 1 { "" } else { "s" },
                if services == 1 { "" } else { "s" }
            ));
            if session
                .prompts
                .yes_no("Uninstall their services as well?", true)?
            {
                units
            } else {
                units[..own].to_vec()
            }
        } else {
            units
        };
        deploy::uninstall(session, &units)
    })
}

/// `prune`: taking down the units whose `rbm.toml` is gone, the way `git
/// prune` forgets what nothing refers to any more.
pub(super) fn prune(options: &Options, shell: &Shell) -> CliResult<()> {
    require_root(shell, "prune")?;
    let directories = machine_directories(options, shell)?;
    let orphaned: Vec<(String, PathBuf)> = Registry::read(&directories)
        .orphaned()
        .into_iter()
        .map(|managed| (managed.unit.clone(), managed.origin.clone()))
        .collect();
    deploy::prune(&session(shell, options), &directories, &orphaned)
}
