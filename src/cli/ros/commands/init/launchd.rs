//! The file `rbm init` writes on a Mac, for launchd: the commands and the
//! sections of the one for systemd, with notes on what launchd takes where
//! systemd has a setting of its own.

use super::{Machine, commands, every_service, how_they_run, string};

/// The file with everything said.
pub(super) fn with_notes(machine: &Machine) -> String {
    let Machine {
        ros1,
        ros_setup,
        master,
        ..
    } = machine;
    // The commands of the example services, as the generation writes them.
    let (foxglove, soem, chassis, autoaim) = if *ros1 {
        (
            "roslaunch foxglove_bridge foxglove_bridge.launch",
            "roslaunch soem_bringup bringup.launch",
            "roslaunch infantry_controller infantry_chassis.launch",
            "roslaunch sp_vision_launch sp_vision.launch config:=sentry.yaml",
        )
    } else {
        (
            "ros2 launch foxglove_bridge foxglove_bridge_launch.xml",
            "ros2 launch soem_bringup bringup.launch.py",
            "ros2 launch infantry_controller infantry_chassis.launch.py",
            "ros2 launch sp_vision_launch sp_vision.launch.py config:=sentry.yaml",
        )
    };
    // `rbm set ros2` is ROS 2's; ROS 1 is told where to find a machine. Under
    // launchd the notes are one fewer, and the last says where the logs go.
    let notes = if *ros1 {
        concat!(
            "# 8) `environment` in [default] holds variables for every service, ROS_IP among\n",
            "#    them to tell other machines where to find this one.\n",
            "# 9) What a service prints goes to /Library/Logs/rbm/<name>.log, which `rbm logs`\n",
            "#    shows: launchd has no journal.\n"
        )
    } else {
        concat!(
            "# 8) `environment` in [default] holds variables for every service; ROS_DOMAIN_ID\n",
            "#    there keeps the DDS traffic of this workspace apart.\n",
            "# 9) `rbm set ros2` writes the ROS DDS variables into the startup files of the shells,\n",
            "#    for the terminals where `ros2 topic list` and the like run.\n",
            "#    Typical use: Foxglove shows the topics and a terminal shows none, as\n",
            "#    the shell is on another domain: `rbm set ros2`, then open a new terminal.\n",
            "# 10) What a service prints goes to /Library/Logs/rbm/<name>.log, which `rbm logs`\n",
            "#    shows: launchd has no journal.\n"
        )
    };
    format!(
        r#"# Services of this workspace as launchd daemons. The file covers everything
# below this directory, and `rbm` works on the nearest one.
#
# Notes:
# 1) each [[services]] becomes <name>.plist, a daemon called <name>, needs only
#    name and command, and runs where this file is. Tip: instead of writing
#    services by hand, run `rbm add` to look into the packages of the workspace:
#    launch files, executables and their arguments.
#    `rbm add --external` offers a package from outside the workspace too.
# 2) a service can list `requires`, the services of this file that must be up
#    first: `rbm apply` starts them before it. Example: if A requires B, B is
#    started first.
# 3) a service can set `enable = false` to start it with the others, but
#    not on boot.
# 4) a service can set `start = "manual"` to leave it out of apply, start,
#    enable and restart. Its plist is still written, and kept from the boot
#    until then: start it with `rbm start <name>`, or include it with `--all`.
#    Useful on demand.
# 5) a service can set `stop = "manual"` to keep it running: stop, disable
#    and uninstall leave it alone, and apply asks before stopping it for a
#    changed file. Name it, or pass `--all`, to stop it.
# 6) a service can set `user = "root"` to run as root, and `source_scripts` of
#    its own, in place of those of [default]: /opt/ros/<distro>/setup.bash
#    alone for a package that came with ROS, or [] to source nothing.
# 7) a service whose source script is missing is skipped with a warning, and
#    the others are still installed. For a package of the workspace, build
#    the workspace first.
{notes}#
{commands}
# Directories below this one that have an rbm.toml of their own, at any depth:
# the commands run here cover them too.
# submodules = ["perception", "src/driver_ws"]

# Where the plists go, and where the services write their logs: the defaults.
[launchd]
plist_dir = "/Library/LaunchDaemons"
log_dir = "/Library/Logs/rbm"

{every_service}
{master}# Example of a service that:
#  - is kept running by `stop = "manual"`: apply and uninstall leave it alone
#  - runs a globally installed package (foxglove_bridge from /opt/ros), so
#    it carries its own `source_scripts` and does not depend on this workspace
#    being built
# [[services]]
# name = "foxglove-bridge"
# command = "{foxglove}"
# description = "ROS2 Foxglove Bridge"
# # In place of the `source_scripts` of [default]; an empty list sources nothing.
# source_scripts = [{ros_setup}]
# # Stopped, disabled or removed only when named.
# stop = "manual"
# # What makes it healthy: `rbm status` shows where its check stands, and `rbm`
# # apply` waits for it to become healthy. `test` is one command as a list:
# # `CMD` or `CMD-SHELL` for a program, `LOG` for a line of its log, `PORT`,
# # `URL`, or `ROS2-TOPIC` and its kind: `ROS1-` or `ROS2-`, then `NODE`,
# # `TOPIC`, `SERVICE` or `ACTION`, and a name.
# healthcheck.test = ["PORT", 8765]
# healthcheck.start_period = "10s"
#
# Example of a service that needs root for the sockets of its fieldbus, as an
# EtherCAT master does: launchd has no capabilities to hand out, so it runs
# as root.
# [[services]]
# name = "soem-bringup"
# command = "{soem}"
# description = "ROS2 Simple Open EtherCAT Master Bringup (https://github.com/AIMEtherCAT/EcatV2_Master)"
# # Runs as root, in place of whoever deploys this file.
# user = "root"
#
# Example of a service that:
#  - depends on another service (soem-bringup)
#  - may perform dangerous operations (e.g. motor control), and
#  - should not start on boot (enable = false), nor with the other
#    services (start = "manual")
# [[services]]
# name = "infantry-chassis"
# command = "{chassis}"
# description = "ROS2 Infantry Chassis Controller"
# # Services of this file that must be up first.
# requires = ["soem-bringup"]
# # Started only when named, and not on boot.
# start = "manual"
# # Started, but not on boot.
# enable = false
#
# Example of a service that sets how soon launchd starts it again when it
# ended, and the variables it runs with.
# [[services]]
# name = "sp-vision-autoaim"
# command = "{autoaim}"
# description = "TongjiSuperPower/sp_vision_25 Auto Aim (via self defined sp_vision_launch)"
# # How launchd keeps this one alive, in place of [default].
# restart = "always"
# restart_sec = 10
# # Variables on top of the `environment` in [default].
# environment = {{ RCUTILS_COLORIZED_OUTPUT = "0" }}
"#,
        ros_setup = string(ros_setup),
        notes = notes,
        commands = commands(*ros1, "plists"),
        every_service = every_service(machine),
        master = master,
        foxglove = foxglove,
        soem = soem,
        chassis = chassis,
        autoaim = autoaim,
    )
}

/// The short file: what there is to edit, and one service saying every key.
pub(super) fn without_notes(machine: &Machine) -> String {
    let launch = if machine.ros1 {
        "roslaunch robot_bringup robot.launch"
    } else {
        "ros2 launch robot_bringup robot.launch.py"
    };
    format!(
        r#"# Services of this workspace as launchd daemons. The file covers everything
# below this directory, and `rbm` works on the nearest one.
#
#   rbm add     add services by looking into the packages of the workspace
#   rbm apply   write the plists, start the services, start them on boot
#   rbm status  see what the services are doing
#
# A service is a [[services]] table at the end of this file, and becomes
# <name>.plist, a daemon called <name>. Everything but name and command is
# optional:
#
{master}# [[services]]
# name = "bringup"
# command = "{launch}"
# description = "What it does, as `rbm status` shows it"
# # Services of this file that must be up first, started before it.
# requires = ["power"]
# # Run as root, in place of whoever deploys this file.
# user = "root"
# # In place of the `source_scripts` of [default]; a relative path starts at
# # this directory.
# source_scripts = [{ros_setup}]
# # How launchd restarts this one, in place of [default].
# restart = "always"
# restart_sec = 10
# # Started only when named, and not on boot.
# start = "manual"
# # Stopped, disabled or removed only when named.
# stop = "manual"
# # Start on boot, which is the default.
# enable = true
# # Variables on top of the `environment` in [default].
# environment.KEY = "value"
#
# Directories below this one that have an rbm.toml of their own, at any depth:
# the commands run here cover them too.
# submodules = ["perception", "src/driver_ws"]

{how_they_run}"#,
        ros_setup = string(&machine.ros_setup),
        how_they_run = how_they_run(machine),
        master = machine.master,
        launch = launch,
    )
}
