//! `rbm install`: the unit files written, nothing started.

use crate::cli::args::Options;
use crate::cli::error::CliResult;
use crate::cli::ros::deploy;
use crate::cli::shell::Shell;

use super::changing;

pub(super) fn run(options: &Options, shell: &Shell) -> CliResult<()> {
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
