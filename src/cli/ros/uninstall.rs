//! `rbm uninstall`: the services stopped, disabled and removed.

use crate::cli::args::Options;
use crate::cli::error::CliResult;
use crate::cli::ros::deploy;
use crate::cli::shell::Shell;

use super::changing;

pub(super) fn run(options: &Options, shell: &Shell) -> CliResult<()> {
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
                .yes_no("Uninstall their services as well?", true)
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
