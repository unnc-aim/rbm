//! colcon, the build tool of a ROS workspace.
//!
//! - [`options`] are the options of `colcon build` that rbm knows: what Tab
//!   offers after `--`, with what each does.
//! - [`sources`] are the packages in the sources of a workspace, found the way
//!   colcon finds them, which says what a build there can build.
//! - [`command`] is the package a service's command runs.
//! - [`defaults`] is the file colcon reads its defaults from, and how `rbm set
//!   build` writes into it.

pub(super) mod command;
pub(in crate::cli) mod defaults;
pub(in crate::cli) mod options;
pub(in crate::cli) mod sources;
