//! `rbm apply`: the unit files written, then every service brought up the
//! way the file says.

use crate::cli::args::Options;
use crate::cli::error::CliResult;
use crate::cli::ros::deploy;
use crate::cli::shell::Shell;

use super::changing;

pub(super) fn run(options: &Options, shell: &Shell) -> CliResult<()> {
    changing(options, shell, "apply", |session, family| {
        deploy::apply(session, &deploy::units(&family.tree))
    })
}
