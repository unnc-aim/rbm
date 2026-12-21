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
//! One file per command: [`init`], [`add`], [`set`], [`install`], [`apply`],
//! [`update`], [`uninstall`], [`lifecycle`] (`start`, `stop`, `restart`,
//! `enable` and `disable`), [`status`], [`logs`], [`list`] and [`prune`]. What
//! they share is here: which file a command works on, and how it gets to root.
//! Around them:
//!
//! - [`config`] reads `rbm.toml`, and finds the nearest one. [`edit`] changes
//!   the file in place, and [`legacy`] turns the file of the earlier tool
//!   into one.
//! - [`distro`] finds the ROS installations of the machine, and
//!   [`introspect`] looks into the packages of a workspace through `ros2`.
//! - [`unit`] turns a service into a unit file, and reads back what rbm wrote
//!   into one; [`registry`] says which units on the machine are rbm's.
//! - [`deploy`] writes the unit files and brings systemd in line with them,
//!   through the calls [`systemd`] spells out.
//! - [`prompt`] asks on the terminal, and [`diff`] shows what changed.

mod add;
mod apply;
pub(super) mod config;
mod deploy;
mod diff;
mod distro;
mod edit;
mod init;
mod install;
mod introspect;
mod legacy;
mod lifecycle;
mod list;
mod logs;
mod prompt;
mod prune;
mod registry;
mod set;
mod status;
mod systemd;
mod uninstall;
mod unit;
mod update;

use std::path::{Path, PathBuf};

use crate::cli::args::{Commands, Given, Options};
use crate::cli::completions::{Account, current_account, is_root};
use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::config::{DEFAULT_UNIT_DIR, FILE_NAME, Family, SYSTEM_FILE, Workspace};
use crate::cli::ros::deploy::Session;
use crate::cli::ros::prompt::Prompts;
use crate::cli::ros::systemd::Systemd;
use crate::cli::shell::Shell;

/// The line between what this workspace declares and what the rest of the
/// family does.
const DIVIDER: &str = "--------------------------------------------------------";

pub fn run(command: &Commands, options: &Options, shell: &Shell) -> CliResult<()> {
    match command {
        Commands::Init { .. } => init::run(options, shell),
        Commands::Add {
            target,
            all_packages,
            update,
            ..
        } => add::run(target.as_deref(), *all_packages, *update, options, shell),
        Commands::Set {
            domain_id,
            rmw,
            localhost_only,
            global,
            ..
        } => {
            // ROS_DOMAIN_ID, RMW_IMPLEMENTATION, ROS_LOCALHOST_ONLY.
            let given = [domain_id, rmw, localhost_only].map(|option| Given::parse(option.clone()));
            // Its `--global` names the files of the machine, not a rbm.toml.
            let mut options = options.clone();
            options.global = *global;
            set::run(&given, &options, shell)
        }
        Commands::Install { .. } => install::run(options, shell),
        Commands::Apply { .. } => apply::run(options, shell),
        Commands::Update { .. } => update::run(options, shell),
        Commands::Uninstall { .. } => uninstall::run(options, shell),
        Commands::Start { services, .. } => lifecycle::start(options, shell, services),
        Commands::Stop { services, .. } => lifecycle::stop(options, shell, services),
        Commands::Restart { services, .. } => lifecycle::restart(options, shell, services),
        Commands::Enable { services, .. } => lifecycle::enable(options, shell, services),
        Commands::Disable { services, .. } => lifecycle::disable(options, shell, services),
        Commands::Status {
            services,
            long,
            machine,
            ..
        } => status::run(options, shell, services, *long, *machine),
        Commands::Logs {
            services,
            recent,
            lines,
            ..
        } => logs::run(options, shell, services, *recent, *lines),
        Commands::List { machine, .. } => list::run(options, shell, *machine),
        Commands::Prune { .. } => prune::run(options, shell),
        Commands::Completions { .. } => unreachable!("handled by the completions module"),
    }
}

/// The family a command works on: the file selected on the command line, or
/// the nearest one.
pub(super) fn locate(options: &Options, shell: &Shell) -> CliResult<Family> {
    let workspace = if let Some(path) = &options.config {
        Workspace::open(path)?
    } else if options.global {
        open_or_hint(Path::new(SYSTEM_FILE), "sudo rbm init --global")?
    } else if options.user {
        let Account { home, .. } = current_account()?;
        let hint = if is_root() {
            "sudo rbm init --user"
        } else {
            "rbm init --user"
        };
        open_or_hint(&home.join(FILE_NAME), hint)?
    } else {
        Workspace::nearest(&current_directory()?)?
    };
    shell.verbose_status(
        "Using",
        format!(
            "{} ({} service{})",
            workspace.path.display(),
            workspace.services().len(),
            if workspace.services().len() == 1 {
                ""
            } else {
                "s"
            }
        ),
    );
    let mut family = if options.config.is_some() {
        Family::alone(workspace)
    } else {
        Family::from(workspace)?
    };
    for note in &family.notes {
        shell.warning(note.clone());
    }
    family.notes.clear();
    Ok(family)
}

/// Where the command was run from.
fn current_directory() -> CliResult<PathBuf> {
    std::env::current_dir()
        .map_err(|error| anyhow::Error::new(error).context("could not find the current directory"))
        .map_err(CliError::from)
}

fn open_or_hint(path: &Path, hint: &str) -> CliResult<Workspace> {
    Workspace::open(path).map_err(|error| {
        if path.is_file() {
            error
        } else {
            CliError::with_help(
                format!("there is no config at {}", path.display()),
                format!("run `{hint}` to create one"),
            )
        }
    })
}

fn session<'a>(shell: &'a Shell, options: &Options) -> Session<'a> {
    Session {
        shell,
        systemd: Systemd::new(shell, options.verbose, options.dry_run),
        prompts: Prompts::new(shell, options.force, options.dry_run),
        include_manual: options.all,
    }
}

/// Changing system services is root's business.
fn require_root(shell: &Shell, action: &str) -> CliResult<()> {
    // A stand-in for systemctl means a test, which runs as whoever starts it.
    if is_root() || std::env::var_os("RBM_SYSTEMCTL").is_some_and(|value| !value.is_empty()) {
        shell.verbose_status("Running", format!("as root for `{action}`"));
        return Ok(());
    }
    Err(CliError::with_help(
        format!("`rbm {action}` changes system services, which needs root"),
        "rerun it with sudo".to_string(),
    ))
}

/// A command that changes what systemd runs: root, and files that may be
/// run as root.
fn changing(
    options: &Options,
    shell: &Shell,
    action: &str,
    operation: impl Fn(&Session, &Family) -> CliResult<()>,
) -> CliResult<()> {
    require_root(shell, action)?;
    let family = locate(options, shell)?;
    for workspace in &family.tree {
        config::trusted(&workspace.path)?;
    }
    operation(&session(shell, options), &family)
}

/// An exit code of a program that was run as it was, such as `systemctl
/// status`: zero is success, anything else is passed on for scripts.
fn pass_on(code: i32) -> CliResult<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(CliError::reported(code))
    }
}

/// Where the units of rbm's are on this machine: the directory of systemd,
/// and those that the file in reach chose for their own. `--machine` and
/// `prune` look through them.
fn machine_directories(options: &Options, shell: &Shell) -> CliResult<Vec<PathBuf>> {
    let mut directories = vec![PathBuf::from(DEFAULT_UNIT_DIR)];
    if options.config.is_some() || options.user || options.global {
        directories.extend(locate(options, shell)?.unit_dirs());
    } else if let Some(workspace) = Workspace::above(&current_directory()?)? {
        directories.extend(Family::from(workspace)?.unit_dirs());
    }
    directories.sort();
    directories.dedup();
    Ok(directories)
}
