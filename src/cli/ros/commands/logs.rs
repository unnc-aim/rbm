//! `rbm logs`: what the services wrote to the journal.

use crate::cli::args::Options;
use crate::cli::error::CliResult;
use crate::cli::ros::deploy::{self, systemd::Systemd};
use crate::cli::shell::Shell;

use super::lifecycle::named;
use super::{locate, pass_on, require_journal};

pub(super) fn run(
    options: &Options,
    shell: &Shell,
    requested: &[String],
    recent: bool,
    lines: usize,
) -> CliResult<()> {
    let family = locate(options, shell)?;
    let units = if requested.is_empty() {
        deploy::units(&family.tree)
            .into_iter()
            .map(|unit| unit.unit)
            .collect()
    } else {
        named(&family, requested)?
    };
    if units.is_empty() {
        shell.result("No services found");
        return Ok(());
    }
    require_journal(shell, "logs")?;
    let systemd = Systemd::new(shell, options.verbose, options.dry_run);
    pass_on(systemd.journal(&units, lines, !recent)?)
}
