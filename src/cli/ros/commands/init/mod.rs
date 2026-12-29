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
use crate::cli::ros::config::{FILE_NAME, Flavour, SYSTEM_FILE, Workspace};
use crate::cli::ros::inspect::distro::{Distro, Generation, ROS_ROOT};
use crate::cli::ros::terminal::prompt::Prompts;
use crate::cli::shell::Shell;

pub fn run(minimal: bool, demo: bool, options: &Options, shell: &Shell) -> CliResult<()> {
    if demo {
        if write(options, shell, Kind::Demo)? {
            shell.note(
                "`rbm apply` starts the two, `rbm status` shows them, `rbm logs` follows them",
            );
        }
        return Ok(());
    }
    if create(options, minimal, shell)? {
        shell.note("add services with `rbm add`, then start them with `rbm apply`");
    }
    Ok(())
}

/// What a new file holds.
#[derive(Clone, Copy)]
enum Kind {
    /// The notes and the examples, or without them under `minimal`.
    Notes { minimal: bool },
    /// The two demo nodes of ROS 2, and nothing else.
    Demo,
}

/// Write the file, and register the new workspace in the one above when
/// agreed: whether anything was written. With `minimal` the file is the short
/// one. `rbm submodule add` writes a file for a directory without one the same
/// way.
pub(super) fn create(options: &Options, minimal: bool, shell: &Shell) -> CliResult<bool> {
    write(options, shell, Kind::Notes { minimal })
}

/// [`create`] for any file `rbm init` writes: the rules are the same whatever
/// the file holds, so the demo is refused, listed and registered as the rest.
fn write(options: &Options, shell: &Shell, kind: Kind) -> CliResult<bool> {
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

    let content = content(
        kind,
        Distro::pick(
            &Distro::installed(Path::new(ROS_ROOT)),
            None,
            Distro::from_environment(Path::new(ROS_ROOT)),
        )
        .as_ref(),
        std::env::var("ROS_DOMAIN_ID").ok().as_deref(),
        Flavour::machine(),
    )?;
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

mod demo;
mod launchd;
mod systemd;

/// What the file of `kind` holds, from what the machine has: the `distro`
/// found, the domain of the shell and the service manager. The demo runs the
/// nodes of that distribution, and is refused where there is none, or where it
/// has not the package: before anything is asked or written.
fn content(
    kind: Kind,
    distro: Option<&Distro>,
    domain: Option<&str>,
    flavour: Flavour,
) -> CliResult<String> {
    match kind {
        Kind::Notes { minimal } => Ok(template(distro, domain, minimal, flavour)),
        Kind::Demo => {
            let Some(distro) = distro else {
                return Err(CliError::with_help(
                    "the demo needs ROS 2, and no distribution was found",
                    "install one, or source its setup script, then rerun".to_string(),
                ));
            };
            match demo::refused(distro) {
                Some(error) => Err(error),
                None => Ok(demo::demo(&distro.setup_script(), flavour)),
            }
        }
    }
}

/// A new file for the workspace, naming no account and no shell. With
/// `minimal`, what there is to edit and nothing more: the commands, one
/// commented service with every key, and the sections. Otherwise laid out like
/// the one `ros2-systemd-manager` scaffolds: notes on what a service can say,
/// the commands, the sections filled in from the machine, and a commented
/// example of each kind of service. Nothing runs until a service is added.
/// The file is for the manager of the machine, systemd or launchd.
fn template(
    distro: Option<&Distro>,
    domain: Option<&str>,
    minimal: bool,
    flavour: Flavour,
) -> String {
    let machine = Machine::of(distro, domain, flavour);
    match (flavour, minimal) {
        (Flavour::Systemd, false) => systemd::with_notes(&machine),
        (Flavour::Systemd, true) => systemd::without_notes(&machine),
        (Flavour::Launchd, false) => launchd::with_notes(&machine),
        (Flavour::Launchd, true) => launchd::without_notes(&machine),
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
    fn of(distro: Option<&Distro>, domain: Option<&str>, flavour: Flavour) -> Self {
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
        // where to find a machine. systemd has a journal, launchd a log file
        // per service.
        let unbuffered = (
            "environment.PYTHONUNBUFFERED = \"1\"",
            if flavour == Flavour::Launchd {
                "a Python node prints to its log at once"
            } else {
                "a Python node prints to the journal at once"
            },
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

/// The commands of the file, each on the nearest rbm.toml by default; what
/// `install` and `apply` write is the manager's to say. `rbm set ros2` is ROS 2's.
fn commands(ros1: bool, files: &str) -> String {
    let rest = if ros1 {
        "and start, stop, restart, enable, disable, logs, list and prune."
    } else {
        "and start, stop, restart, enable, disable, logs, list, prune and set."
    };
    format!(
        r#"# Supported commands, each on the nearest rbm.toml by default:
#   rbm add             ask which packages to run, and write the services
#   rbm install         write the {files}; nothing is started
#   rbm apply           write the {files}, start the services, enable them on boot,
#                       restart those whose file changed, and take down what the
#                       file no longer has
#   rbm uninstall       stop, disable and remove the services
#   rbm status          see what the services are doing
# {rest}
#   --all               include the services with start or stop set to manual
#   --dry-run           list what would be done without changing anything
#   --force             take yes for every question
# The commands that need root ask for the password themselves in a terminal;
# `--dry-run` needs no root, and in a script `sudo` goes in front.
"#
    )
}

/// The `[default]` of the full file: what every service takes.
fn every_service(machine: &Machine) -> String {
    format!(
        "# What every service takes, unless one of them says otherwise: the variables,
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
{variables}restart = \"on-failure\"
restart_sec = 3
# Scripts a shell sources before it runs a command, in order; a relative path
# starts at this directory.
{source_scripts}
",
        variables = machine.variables,
        source_scripts = machine.source_scripts,
    )
}

/// The `[default]` of the short file.
fn how_they_run(machine: &Machine) -> String {
    format!(
        "# How the services run, unless one of them says otherwise: without `user` and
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
{variables}restart = \"on-failure\"
restart_sec = 3
# Scripts a shell sources before it runs a command; a relative path
# starts at this directory.
{source_scripts}
",
        variables = machine.variables,
        source_scripts = machine.source_scripts,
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
