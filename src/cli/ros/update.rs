//! `rbm update`: what was deployed before is stopped, what the file no longer
//! has is removed, and the rest is applied.

use crate::cli::args::Options;
use crate::cli::error::CliResult;
use crate::cli::ros::deploy;
use crate::cli::shell::Shell;

use super::changing;

pub(super) fn run(options: &Options, shell: &Shell) -> CliResult<()> {
    changing(options, shell, "update", deploy::update)
}
