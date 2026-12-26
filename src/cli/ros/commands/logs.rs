//! `rbm logs`: what the services wrote, to the journal under systemd and to
//! a file of their own under launchd.

use std::path::PathBuf;

use crate::cli::args::Options;
use crate::cli::error::CliResult;
use crate::cli::ros::config::Flavour;
use crate::cli::ros::deploy::{self, log_file};
use crate::cli::shell::Shell;

use super::lifecycle::named;
use super::{locate, manager, pass_on, require_journal};

pub(super) fn run(
    options: &Options,
    shell: &Shell,
    requested: &[String],
    recent: bool,
    lines: usize,
) -> CliResult<()> {
    let family = locate(options, shell)?;
    let flavour = family.flavour()?;
    let all = deploy::units(&family.tree);
    let names = if requested.is_empty() {
        all.iter().map(|unit| unit.unit.clone()).collect()
    } else {
        named(&family, requested)?
    };
    let services: Vec<(String, PathBuf)> = all
        .iter()
        .filter(|unit| names.contains(&unit.unit))
        .map(|unit| (unit.unit.clone(), log_file(unit)))
        .collect();
    if services.is_empty() {
        shell.result("No services found");
        return Ok(());
    }
    // The journal is root's, or a group's; the files of launchd are read as
    // they are.
    if flavour == Flavour::Systemd {
        require_journal(shell, "logs")?;
    }
    for (unit, file) in &services {
        if flavour == Flavour::Launchd && !file.is_file() {
            shell.note(format!("no log of {unit} yet"));
        }
    }
    let manager = manager(shell, options, family.unit_dirs(), flavour);
    pass_on(manager.logs(&services, lines, !recent)?)
}
