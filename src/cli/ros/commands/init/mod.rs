//! Creating `rbm.toml` for a workspace from what the machine has.
//!
//! Inside a workspace already, the new file joins it: the question is asked
//! once, and the directory is registered in the `submodules` of the file above.

use std::path::{Path, PathBuf};

use crate::cli::args::Options;
use crate::cli::completions::current_account;
use crate::cli::error::{CliError, CliResult};
use crate::cli::root::{self, is_root};
use crate::cli::ros::config::edit;
use crate::cli::ros::config::{FILE_NAME, SYSTEM_FILE, Workspace};
use crate::cli::ros::inspect::distro::{Distro, Generation, ROS_ROOT};
use crate::cli::ros::terminal::prompt::Prompts;
use crate::cli::shell::Shell;

pub fn run(minimal: bool, options: &Options, shell: &Shell) -> CliResult<()> {
    if create(options, minimal, shell)? {
        shell.note("add services with `rbm add`, then start them with `rbm apply`");
    }
    Ok(())
}

/// Write the file, and register the new workspace in the one above when
/// agreed: whether anything was written. With `minimal` the file is the short
/// one. `rbm submodule add` writes a file for a directory without one the same
/// way.
pub(super) fn create(options: &Options, minimal: bool, shell: &Shell) -> CliResult<bool> {
    let prompts = Prompts::new(shell, options.force, options.dry_run);
    let identity = Identity::current()?;
    let target = target(options, &identity)?;
    let directory = target.parent().unwrap_or(Path::new(".")).to_path_buf();
    if target.is_file() && !options.force {
        return Err(CliError::with_help(
            format!("{} already exists", target.display()),
            "edit it, or rerun with `--force` to write it again".to_string(),
        ));
    }
    // Before the first question: the answer would be asked for again as root.
    if options.global && !options.dry_run {
        root::require(
            shell,
            CliError::with_help(
                format!("`rbm init --global` writes {SYSTEM_FILE}, which needs root"),
                "rerun it with sudo",
            ),
        )?;
    }
    // The same goes for a directory, or a file, that only root may write.
    super::require_writable(options, shell, &target)?;

    let content = template(
        Distro::pick(
            &Distro::installed(Path::new(ROS_ROOT)),
            None,
            Distro::from_environment(Path::new(ROS_ROOT)),
        )
        .as_ref(),
        std::env::var("ROS_DOMAIN_ID").ok().as_deref(),
        minimal,
    );
    if let Err(error) = Workspace::parse(&directory, &target, &content) {
        // rbm wrote the file itself.
        return Err(CliError::failure(format!(
            "the new {} would not read back: {}",
            target.display(),
            error.message
        )));
    }

    // Inside a workspace already: a file here joins it, when agreed.
    let mut registered = None;
    let nested = options.config.is_none() && !options.user && !options.global && !target.exists();
    if let (true, Some((above, relative))) = (nested, enclosing(&directory)?) {
        let question = format!(
            "This directory is inside the workspace of {}; register it there?",
            above.display()
        );
        if prompts.yes_no(&question, true)? {
            registered = Some((above, relative));
        }
    }

    if options.dry_run {
        shell.status("Planned", format!("write {}", target.display()));
        if let Some((above, _)) = &registered {
            shell.status(
                "Planned",
                format!("register this directory in {}", above.display()),
            );
        }
        return Ok(false);
    }
    if let Some(parent) = target.parent().filter(|parent| !parent.exists()) {
        std::fs::create_dir_all(parent).map_err(|error| {
            anyhow::Error::new(error).context(format!("could not create {}", parent.display()))
        })?;
    }
    std::fs::write(&target, &content).map_err(|error| {
        anyhow::Error::new(error).context(format!("could not write {}", target.display()))
    })?;
    if let Some((uid, gid)) = identity.owner.filter(|_| is_root()) {
        // Written by root for the user who asked: the file is theirs.
        let _ = std::os::unix::fs::chown(&target, Some(uid), Some(gid));
    }
    shell.status("Created", target.display());
    if let Some((above, relative)) = registered {
        let written = edit::register_submodule(&above, &relative)
            .map_err(|error| CliError::failure(error.to_string()))?;
        if written {
            shell.status("Registered", format!("{relative} in {}", above.display()));
        } else {
            shell.verbose_status(
                "Registered",
                format!("{relative} in {} already", above.display()),
            );
        }
    }
    Ok(true)
}

/// The file to write: the one selected, or `rbm.toml` in the current directory.
fn target(options: &Options, identity: &Identity) -> CliResult<PathBuf> {
    if let Some(path) = &options.config {
        return Ok(path.clone());
    }
    if options.global {
        return Ok(PathBuf::from(SYSTEM_FILE));
    }
    if options.user {
        return Ok(identity.home.join(FILE_NAME));
    }
    let current = std::env::current_dir().map_err(|error| {
        anyhow::Error::new(error).context("could not find the current directory")
    })?;
    Ok(current.join(FILE_NAME))
}

/// The workspace above `directory`, and `directory` as its `submodules` entry.
fn enclosing(directory: &Path) -> CliResult<Option<(PathBuf, String)>> {
    let Some(above) = Workspace::above(directory)? else {
        return Ok(None);
    };
    let absolute = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let relative = absolute(directory)
        .strip_prefix(absolute(&above.directory))
        .map(|relative| relative.to_string_lossy().into_owned())
        .map_err(|_| {
            CliError::failure(format!(
                "{} is not below {}",
                directory.display(),
                above.directory.display()
            ))
        })?;
    Ok(Some((above.path, relative)))
}

/// The home of whoever runs rbm. A new file names neither an account nor a
/// shell: the services run as whoever deploys them, and an account or a shell
/// read off one machine would be wrong on the next.
struct Identity {
    home: PathBuf,
    /// The user who asked for root, when root is running.
    owner: Option<(u32, u32)>,
}

impl Identity {
    fn current() -> CliResult<Self> {
        let account = current_account()?;
        Ok(Identity {
            home: account.home,
            owner: account.owner.map(|owner| (owner.uid, owner.gid)),
        })
    }
}

/// A new file for the workspace, naming no account and no shell. With
/// `minimal`, what there is to edit and nothing more: the commands, one
/// commented service with every key, and the sections. Otherwise laid out like
/// the one `ros2-systemd-manager` scaffolds: notes on what a service can say,
/// the commands, the sections filled in from the machine, and a commented
/// example of each kind of service. Nothing runs until a service is added.
fn template(distro: Option<&Distro>, domain: Option<&str>, minimal: bool) -> String {
    let machine = Machine::of(distro, domain);
    if minimal {
        without_notes(&machine)
    } else {
        with_notes(&machine)
    }
}

/// What a new file takes from the machine it is written on.
struct Machine {
    /// catkin builds a ROS 1 workspace into `devel`, colcon a ROS 2 one into
    /// `install`; and nothing in ROS 1 runs before a master does.
    ros1: bool,
    /// The setup script of the ROS installation, Jazzy as the example on a
    /// machine without one.
    ros_setup: String,
    /// The `source_scripts` of `[default]` as a line, commented out without
    /// an installation to source.
    source_scripts: String,
    /// The variables of `[default]` as lines, one a variable: the domain of
    /// the shell when there is one, and others that robots often set,
    /// commented. An inline table stays on one line, which an editor that
    /// knows TOML 1.0 only insists on; `environment.KEY = value` spreads them.
    variables: String,
    /// A commented `roscore` for ROS 1, and nothing for ROS 2.
    master: &'static str,
}

impl Machine {
    fn of(distro: Option<&Distro>, domain: Option<&str>) -> Self {
        let ros1 = distro.is_some_and(|distro| distro.generation == Generation::Ros1);
        // Jazzy is the example on a machine without a distribution.
        let ros_setup = distro
            .map_or_else(
                || Path::new("/opt/ros/jazzy/setup.bash").to_path_buf(),
                Distro::setup_script,
            )
            .to_string_lossy()
            .into_owned();
        let workspace_setup = if ros1 {
            "devel/setup.bash"
        } else {
            "install/setup.bash"
        };
        let source_scripts = format!(
            "{} = [{}, {}]",
            if distro.is_some() {
                "source_scripts"
            } else {
                "# source_scripts"
            },
            string(&ros_setup),
            string(workspace_setup)
        );
        // A domain is what ROS 2 networks are told apart by; ROS 1 is told
        // where to find a machine.
        let unbuffered = (
            "environment.PYTHONUNBUFFERED = \"1\"",
            "a Python node prints to the journal at once",
        );
        let variables = if ros1 {
            table(
                &[],
                &[
                    (
                        "environment.ROS_IP = \"192.168.1.10\"",
                        "for other machines to find this one",
                    ),
                    (
                        "environment.ROS_MASTER_URI = \"http://192.168.1.10:11311\"",
                        "where roscore runs, when on another machine",
                    ),
                    unbuffered,
                ],
            )
        } else {
            match domain {
                Some(domain) => table(
                    &[(
                        &format!("environment.ROS_DOMAIN_ID = {domain}"),
                        "tells networks apart",
                    )],
                    &[
                        (
                            "environment.ROS_LOCALHOST_ONLY = \"1\"",
                            "no other machine on the network",
                        ),
                        (
                            "environment.RMW_IMPLEMENTATION = \"rmw_cyclonedds_cpp\"",
                            "needs the package of that implementation installed",
                        ),
                        unbuffered,
                    ],
                ),
                None => table(
                    &[],
                    &[
                        ("environment.ROS_DOMAIN_ID = 0", "tells networks apart"),
                        (
                            "environment.ROS_LOCALHOST_ONLY = \"1\"",
                            "no other machine on the network",
                        ),
                        (
                            "environment.RMW_IMPLEMENTATION = \"rmw_cyclonedds_cpp\"",
                            "needs the package of that implementation installed",
                        ),
                        unbuffered,
                    ],
                ),
            }
        };
        Machine {
            ros1,
            ros_setup,
            source_scripts,
            variables,
            master: if ros1 {
                "# ROS 1 needs a master before anything else runs.\n\
                 # [[services]]\n\
                 # name = \"roscore\"\n\
                 # command = \"roscore\"\n\
                 #\n"
            } else {
                ""
            },
        }
    }
}

/// Lines of a table, a comment at the end of each, the comments in one
/// column: `real` as it is written, `commented` with a `# ` in front, to take
/// in by removing it.
fn table(real: &[(&str, &str)], commented: &[(&str, &str)]) -> String {
    // The width of the longest line, with a space to spare before a comment.
    let longest = real
        .iter()
        .chain(commented)
        .map(|(line, _)| line.chars().count())
        .max()
        .unwrap_or(0)
        + 1;
    real.iter()
        .map(|(line, comment)| format!("{line:width$} # {comment}\n", width = longest + 2))
        // The `# ` in front of a commented line is part of its width.
        .chain(
            commented
                .iter()
                .map(|(line, comment)| format!("# {line:longest$} # {comment}\n")),
        )
        .collect()
}

/// The file with everything said, laid out like the one
/// `ros2-systemd-manager` scaffolds.
fn with_notes(machine: &Machine) -> String {
    let Machine {
        ros1,
        ros_setup,
        source_scripts,
        variables,
        master,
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
    // `rbm set` is ROS 2's; ROS 1 is told where to find a machine.
    let (notes, commands) = if *ros1 {
        (
            "# 9) `environment` in [default] holds variables for every service, ROS_IP among\n\
             #    them to tell other machines where to find this one.\n",
            "and start, stop, restart, enable, disable, logs, list and prune.",
        )
    } else {
        (
            "# 9) `environment` in [default] holds variables for every service; ROS_DOMAIN_ID\n\
             #    there keeps the DDS traffic of this workspace apart.\n\
             # 10) `rbm set` writes the ROS DDS variables into the startup files of the shells,\n\
             #    for the terminals where `ros2 topic list` and the like run.\n\
             #    Typical use: Foxglove shows the topics and a terminal shows none, as\n\
             #    the shell is on another domain: `rbm set`, then open a new terminal.\n",
            "and start, stop, restart, enable, disable, logs, list, prune and set.",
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
#    options.CPUAffinity = "1 2" on a line of its own.
# 4) a service can set `enable = false` to start it with the others, but
#    not on boot.
# 5) a service can set `start = "manual"` to leave it out of apply, start,
#    enable and restart. Its unit is still written; start it with
#    `rbm start <name>`, or include it with `--all`. Useful on demand.
# 6) a service can set `stop = "manual"` to keep it running: stop, disable,
#    update and uninstall leave it alone. Name it, or pass `--all`, to stop it.
# 7) a service can set `user = "root"` to run as root, and `source_scripts` of
#    its own, in place of those of [default]: /opt/ros/<distro>/setup.bash
#    alone for a package that came with ROS, or [] to source nothing.
# 8) a service whose source script is missing is skipped with a warning, and
#    the others are still installed. For a package of the workspace, build
#    the workspace first.
{notes}#
# Supported commands, each on the nearest rbm.toml by default:
#   rbm add             ask which packages to run, and write the services
#   rbm install         write the unit files; nothing is started
#   rbm apply           write the unit files, start the services, enable them on boot
#   rbm update          stop what it ran before, remove what is gone, apply
#   rbm uninstall       stop, disable and remove the services
#   rbm status          see what the services are doing
# {commands}
#   --all               include the services with start or stop set to manual
#   --dry-run           list what would be done without changing anything
#   --force             take yes for every question
# The commands that need root ask for the password themselves in a terminal;
# `--dry-run` needs no root, and in a script `sudo` goes in front.

# Directories below this one that have an rbm.toml of their own, at any depth:
# the commands run here cover them too.
# submodules = ["perception", "src/driver_ws"]

# Where the units go, and what brings them up at boot: the defaults.
[systemd]
unit_dir = "/etc/systemd/system"
wanted_by = "multi-user.target"

# What every service takes, unless one of them says otherwise: the variables,
# the restart policy and the source scripts. Without `user`, the
# services run as whoever deploys this file, with that user's group and home;
# without `shell`, with the login shell of that user when that is Bash, Zsh,
# a POSIX shell or Fish, and with `/bin/bash` when it is not.
[default]
# Variables for every service, a string, an integer or a boolean each; a service
# adds its own with `environment`, on top of these or in place of their values.
# An inline table stays on one line; `environment.KEY = value` writes them one
# a line, and reads the same. Some that robots often set are commented here,
# ready to take in by removing the `# `.
{variables}restart = "on-failure"
restart_sec = 3
# Scripts a shell sources before it runs a command, in order; a relative path
# starts at this directory.
{source_scripts}

{master}# Example of a service that:
#  - is kept running by `stop = "manual"`: apply, update and uninstall
#    leave it alone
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
        source_scripts = source_scripts,
        notes = notes,
        commands = commands,
        variables = variables,
        master = master,
        foxglove = foxglove,
        soem = soem,
        chassis = chassis,
        autoaim = autoaim,
    )
}

/// The short file: what there is to edit, and one service saying every key.
fn without_notes(machine: &Machine) -> String {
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
#
# Directories below this one that have an rbm.toml of their own, at any depth:
# the commands run here cover them too.
# submodules = ["perception", "src/driver_ws"]

# How the services run, unless one of them says otherwise: without `user` and
# `shell`, the services run as whoever deploys this file, in that user's group
# and home, with that login shell when it is Bash, Zsh, a POSIX shell or Fish
# and with `/bin/bash` when it is not. A service sets user, group, home,
# source_scripts, restart, restart_sec or environment of its own.
[default]
# Variables for every service, a string, an integer or a boolean each; a service
# adds its own with `environment`, on top of these or in place of their values.
# An inline table stays on one line; `environment.KEY = value` writes them one
# a line, and reads the same. Some that robots often set are commented here,
# ready to take in by removing the `# `.
{variables}restart = "on-failure"
restart_sec = 3
# Scripts a shell sources before it runs a command; a relative path
# starts at this directory.
{source_scripts}
"#,
        ros_setup = string(&machine.ros_setup),
        source_scripts = machine.source_scripts,
        variables = machine.variables,
        master = machine.master,
        launch = launch,
    )
}

/// A string as TOML writes it.
fn string(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for character in text.chars() {
        match character {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\n' => quoted.push_str("\\n"),
            '\t' => quoted.push_str("\\t"),
            character => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests;
