//! The file `rbm init --demo` writes: `[default]` with the ROS installation
//! found as what a shell sources, and the two demo nodes of ROS 2 as the
//! services, and nothing else.

use std::path::Path;

use crate::cli::error::CliError;
use crate::cli::ros::config::Flavour;
use crate::cli::ros::inspect::distro::{Distro, Generation};

use super::string;

/// The package of ROS 2 the two demo nodes are in.
pub(super) const DEMO_PACKAGE: &str = "demo_nodes_py";

/// Why the demo cannot be written for the distribution found, when it cannot:
/// its nodes are ROS 2's, and this distribution does not have the package.
pub(super) fn refused(distro: &Distro) -> Option<CliError> {
    if distro.prefix.join("share").join(DEMO_PACKAGE).is_dir() {
        return None;
    }
    let help = if distro.generation == Generation::Ros1 {
        "the demo nodes are ROS 2's: install a ROS 2 distribution, then rerun".to_string()
    } else {
        format!("sudo apt install ros-{}-demo-nodes-py", distro.name)
    };
    Some(CliError::with_help(
        format!("the demo needs the package {DEMO_PACKAGE}, which this ROS does not have"),
        help,
    ))
}

/// The file of the demo: the two nodes under a `[default]` that sources the
/// ROS installation at `setup`. Under launchd the services are daemons, under
/// systemd units; nothing else differs.
pub(super) fn demo(setup: &Path, flavour: Flavour) -> String {
    let units = match flavour {
        Flavour::Launchd => "launchd daemons",
        Flavour::Systemd => "systemd units",
    };
    format!(
        r#"# The demo nodes of ROS 2 as {units}: `talker` publishes Hello World, and
# `listener` hears it. The file covers everything below this directory, and
# `rbm` works on the nearest one; `rbm add` adds services of your own.

[default]
# How the services run, unless one of them says otherwise: without `user` and
# `shell`, they run as whoever deploys this file. They are started again when
# one of them fails.
restart = "on-failure"
restart_sec = 3
# Scripts a shell sources before it runs a command, in order; a relative path
# starts at this directory.
source_scripts = [{setup}]

# The demo nodes of ROS 2: as simple as a service gets.
[[services]]
name = "talker"
command = "ros2 run {package} talker"
description = "ROS 2 demo: publishes Hello World"

[[services]]
name = "listener"
command = "ros2 run {package} listener"
description = "ROS 2 demo: hears what the talker says"
"#,
        units = units,
        setup = string(&setup.to_string_lossy()),
        package = DEMO_PACKAGE,
    )
}
