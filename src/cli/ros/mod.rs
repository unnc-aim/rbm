//! Running ROS workspaces as systemd services: the successor of the
//! `ros2-systemd-manager` Makefile.
//!
//! Where the Makefile had a target per operation, with or without a service
//! name, `rbm` has a command: `rbm start chassis` for one service, `rbm start`
//! for the workspace, `rbm start --all` to include the services that stand
//! aside by default.
//!
//! Every command works on the nearest `rbm.toml`. A command that takes no
//! service names acts on that workspace and the submodules it registers; a
//! service of any workspace above it can still be named.
//!
//! A directory per part of the job:
//!
//! - [`commands`] is the command line of each command, and what they share:
//!   which file a command works on, and how it gets to root.
//! - [`config`] reads `rbm.toml` and finds the nearest one; [`config::edit`]
//!   changes the file in place.
//! - [`deploy`] writes the unit files and brings systemd in line with them:
//!   [`deploy::unit`] turns a service into a unit file, and reads back what
//!   rbm wrote into one; [`deploy::registry`] says which units on the machine
//!   are rbm's; [`deploy::systemd`] spells out the calls to systemctl.
//! - [`inspect`] finds the ROS installations of the machine and looks into the
//!   packages of a workspace.
//! - [`health`] runs the `test` a service names in `[services.healthcheck]`, and
//!   counts what came of them between commands.
//! - [`colcon`] is the build tool of a workspace: the options of its `build`,
//!   the packages in the sources, the package a service's command runs, and
//!   the defaults it reads.
//! - [`catkin`] is the build tool of ROS 1: the keys of the configuration
//!   `catkin build` reads in a workspace, and the file it keeps them in.
//! - [`yaml`] is a YAML document as the files of those two are read and written.
//! - [`terminal`] asks on the terminal, and shows what changed.

pub(super) mod catkin;
pub(super) mod colcon;
pub(super) mod commands;
pub(super) mod config;
mod deploy;
mod health;
mod inspect;
mod terminal;
mod yaml;

use crate::cli::args::{Commands, Options};
use crate::cli::error::CliResult;
use crate::cli::shell::Shell;

pub fn run(command: &Commands, options: &Options, shell: &Shell) -> CliResult<()> {
    commands::run(command, options, shell)
}
