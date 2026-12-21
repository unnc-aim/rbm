//! `rbm prune`: taking down the units whose `rbm.toml` is gone, the way
//! `git prune` forgets what nothing refers to any more.

use std::path::PathBuf;

use crate::cli::args::Options;
use crate::cli::error::CliResult;
use crate::cli::ros::deploy;
use crate::cli::ros::registry::Registry;
use crate::cli::shell::Shell;

use super::{machine_directories, require_root, session};

pub(super) fn run(options: &Options, shell: &Shell) -> CliResult<()> {
    require_root(shell, "prune")?;
    let directories = machine_directories(options, shell)?;
    let orphaned: Vec<(String, PathBuf)> = Registry::read(&directories)
        .orphaned()
        .into_iter()
        .map(|managed| (managed.unit.clone(), managed.origin.clone()))
        .collect();
    deploy::prune(&session(shell, options), &directories, &orphaned)
}
