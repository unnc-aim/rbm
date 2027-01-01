//! catkin_tools, the build tool of a ROS 1 workspace.
//!
//! - [`config`] is the configuration it keeps per workspace, the file of the
//!   active profile under `.catkin_tools`, and how `rbm set catkin` writes it.
//! - [`options`] are the keys of that configuration, with what catkin starts
//!   with.
//! - [`build`] is what `catkin build` takes, which Tab offers after the `--`
//!   of `rbm build` in a workspace of catkin.

pub(in crate::cli) mod build;
pub(in crate::cli) mod config;
pub(in crate::cli) mod options;
