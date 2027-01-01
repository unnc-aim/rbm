//! The file `rbm init` writes for systemd, laid out like the one
//! `ros2-systemd-manager` scaffolds.

use super::{Machine, commands, every_service, how_they_run, string};

/// The file with everything said, laid out like the one
/// `ros2-systemd-manager` scaffolds.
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
    // `rbm set ros2` is ROS 2's; ROS 1 is told where to find a machine.
    let notes = if *ros1 {
        concat!(
            "# 9) `environment` in [default] holds variables for every service, ROS_IP among\n",
            "#    them to tell other machines where to find this one.\n"
        )
    } else {
        concat!(
            "# 9) `environment` in [default] holds variables for every service; ROS_DOMAIN_ID\n",
            "#    there keeps the DDS traffic of this workspace apart.\n",
            "# 10) `rbm set ros2` writes the ROS DDS variables into the startup files of the shells,\n",
            "#    for the terminals where `ros2 topic list` and the like run.\n",
            "#    Typical use: Foxglove shows the topics and a terminal shows none, as\n",
            "#    the shell is on another domain: `rbm set ros2`, then open a new terminal.\n"
        )
    };
    format!(
        r#"# Services of this workspace as systemd units. The file covers everything
# below this directory, and `rbm` works on the nearest one.
#
# Notes:
# 1) each [[services]] becomes <name>.service, needs only name and command, and
#    runs where this file is. Tip: instead of writing services by hand, run
#    `rbm add` to look into the packages of the workspace: launch files,
#    executables and their arguments.
#    `rbm add --external` offers a package from outside the workspace too.
# 2) a service can list `requires`, the services of this file that must be up
#    first. Example: if A requires B, unit A gets Requires=B and After=B.
# 3) a service can set `options`, settings of the [Service] section, as systemd
#    takes them: options = {{ CPUAffinity = "1 2", Nice = -5 }} on one line, or
#    options.CPUAffinity = "1 2" on a line of its own. The keys of the [Unit]
#    section go under `unit`, as systemd names them: unit.After = "docker.service".
# 4) a service can set `enable = false` to start it with the others, but
#    not on boot.
# 5) a service can set `start = "manual"` to leave it out of apply, start,
#    enable and restart. Its unit is still written; start it with
#    `rbm start <name>`, or include it with `--all`. Useful on demand.
# 6) a service can set `stop = "manual"` to keep it running: stop, disable
#    and uninstall leave it alone, and apply asks before stopping it for a
#    changed file. Name it, or pass `--all`, to stop it.
# 7) a service can set `user = "root"` to run as root, and `source_scripts` of
#    its own, in place of those of [default]: /opt/ros/<distro>/setup.bash
#    alone for a package that came with ROS, or [] to source nothing.
# 8) a service whose source script is missing is skipped with a warning, and
#    the others are still installed. For a package of the workspace, build
#    the workspace first.
{notes}#
{commands}
# Directories below this one that have an rbm.toml of their own, at any depth:
# the commands run here cover them too.
# submodules = ["perception", "src/driver_ws"]

# Where the units go, and what brings them up at boot: the defaults.
[systemd]
unit_dir = "/etc/systemd/system"
wanted_by = "multi-user.target"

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
# Example of a service that:
#  - requires specific capabilities (CAP_NET_RAW, CAP_NET_ADMIN) to run without root
# [[services]]
# name = "soem-bringup"
# command = "{soem}"
# description = "ROS2 Simple Open EtherCAT Master Bringup (https://github.com/AIMEtherCAT/EcatV2_Master)"
# # Settings of the [Service] section, as systemd takes them, a line each.
# options.CapabilityBoundingSet = "CAP_NET_RAW CAP_NET_ADMIN"
# options.AmbientCapabilities = "CAP_NET_RAW CAP_NET_ADMIN"
# # Keys of the [Unit] section, as systemd names them.
# unit.After = "docker.service"
# # Or `user = "root"`, to run it as root instead.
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
# Example of a service that sets where and how it runs: the cores it runs on,
# a higher priority (-20 is the highest), and the groups that may open serial
# ports and cameras.
# [[services]]
# name = "sp-vision-autoaim"
# command = "{autoaim}"
# description = "TongjiSuperPower/sp_vision_25 Auto Aim (via self defined sp_vision_launch)"
# options.CPUAffinity = "1 2 3"
# options.Nice = -10
# options.SupplementaryGroups = "dialout video"
# # How systemd restarts this one, in place of [default].
# restart = "always"
# restart_sec = 10
# # Variables on top of the `environment` in [default].
# environment = {{ RCUTILS_COLORIZED_OUTPUT = "0" }}
"#,
        ros_setup = string(ros_setup),
        notes = notes,
        commands = commands(*ros1, "unit files"),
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
        r#"# Services of this workspace as systemd units. The file covers everything
# below this directory, and `rbm` works on the nearest one.
#
#   rbm add     add services by looking into the packages of the workspace
#   rbm apply   write the unit files, start the services, start them on boot
#   rbm status  see what the services are doing
#
# A service is a [[services]] table at the end of this file, and becomes
# <name>.service. Everything but name and command is optional:
#
{master}# [[services]]
# name = "bringup"
# command = "{launch}"
# description = "What it does, as systemd shows it"
# # Units that must be up first; services of this file.
# requires = ["power"]
# # Settings of the [Service] section, as systemd takes them, a line each.
# options.CPUAffinity = "2 3"
# options.Nice = -10
# # Keys of the [Unit] section, as systemd names them.
# unit.After = "docker.service"
# # Run as root, in place of whoever deploys this file.
# user = "root"
# # In place of the `source_scripts` of [default]; a relative path starts at
# # this directory.
# source_scripts = [{ros_setup}]
# # How systemd restarts this one, in place of [default].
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
# # What makes it healthy: `rbm apply` waits for it. `test` is one command as a
# # list: `CMD` or `CMD-SHELL`, `LOG`, `PORT`, `URL`, or `ROS2-TOPIC` and
# # its kind (`ROS1-` or `ROS2-`, then `NODE`, `TOPIC`, `SERVICE` or
# # `ACTION`) and a name.
# healthcheck.test = ["PORT", 8765]
# healthcheck.start_period = "10s"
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
