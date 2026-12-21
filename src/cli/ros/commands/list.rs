//! `rbm list`: the unit names, one per line, for scripts.

use crate::cli::args::Options;
use crate::cli::error::CliResult;
use crate::cli::ros::deploy::registry::Registry;
use crate::cli::shell::Shell;

use super::{DIVIDER, locate, machine_directories};

pub(super) fn run(options: &Options, shell: &Shell, machine: bool) -> CliResult<()> {
    let color = shell.result_color();
    if machine {
        // Names only, so that a script can read one from each line; where
        // each comes from is what `rbm status --machine` shows.
        let registry = Registry::read(&machine_directories(options, shell)?);
        for managed in registry.all() {
            shell.result(managed.unit.clone());
        }
        return Ok(());
    }
    let family = locate(options, shell)?;
    for (position, workspace) in family.members().enumerate() {
        if position == family.tree.len() {
            shell.result(color.dim(DIVIDER));
        }
        for unit in workspace.units() {
            shell.result(unit.unit);
        }
    }
    Ok(())
}
