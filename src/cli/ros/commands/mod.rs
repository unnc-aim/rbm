//! The commands, and what they share: the file a command works on, and how it
//! gets to root.
//!
//! One file per command: [`init`], [`add`], [`build`], [`set`], [`status`],
//! [`logs`] and [`list`]. The ones that are a few lines each sit together:
//! [`lifecycle`] has `start`, `stop`, `restart`, `enable` and `disable`, and
//! [`units`] has `install`, `apply`, `update`, `uninstall` and `prune`.
//! [`submodule`] is a command with subcommands of its own, one file each.

pub(in crate::cli) mod add;
mod build;
mod init;
mod lifecycle;
mod list;
mod logs;
pub(in crate::cli) mod set;
mod status;
pub(in crate::cli) mod submodule;
mod units;

use std::path::{Path, PathBuf};

use crate::cli::args::{Commands, Given, Options, SetCommand};
use crate::cli::completions::{self, Account, current_account};
use crate::cli::error::{CliError, CliResult};
use crate::cli::root::{self, is_root};
use crate::cli::ros::config::{
    self, DEFAULT_PLIST_DIR, DEFAULT_UNIT_DIR, FILE_NAME, Family, Flavour, SYSTEM_FILE, Workspace,
};
use crate::cli::ros::deploy::launchd::Launchd;
use crate::cli::ros::deploy::systemd::{self, Systemd};
use crate::cli::ros::deploy::{Manager, Session};
use crate::cli::ros::terminal::prompt::Prompts;
use crate::cli::shell::{DIVIDER, Shell};

pub(super) fn run(command: &Commands, options: &Options, shell: &Shell) -> CliResult<()> {
    match command {
        Commands::Init { minimal, .. } => init::run(*minimal, options, shell),
        Commands::Build {
            services, colcon, ..
        } => build::run(options, shell, services, colcon),
        Commands::Add {
            target,
            all_packages,
            external,
            update,
            list,
            choices,
            ..
        } => add::run(
            add::Order {
                target: target.as_deref(),
                all_packages: *all_packages,
                external: *external,
                update: *update,
                list: *list,
                choices,
            },
            options,
            shell,
        ),
        Commands::Set {
            domain_id,
            rmw,
            localhost_only,
            global,
            confirm,
            command,
        } => {
            // The completion and the defaults of colcon have options of their
            // own: those of `rbm set` would be lost on them, so they are
            // refused rather than ignored.
            if let Some(command) = command {
                let own = domain_id.is_some()
                    || rmw.is_some()
                    || localhost_only.is_some()
                    || *global
                    || confirm.force
                    || confirm.dry_run;
                if own {
                    return Err(CliError::with_help(
                        format!("`rbm set {}` takes no option of `rbm set`", command.name()),
                        "the options of the subcommand go after its own name".to_string(),
                    ));
                }
                return match command {
                    SetCommand::Completion { command } => completions::run(command, shell),
                    SetCommand::Build {
                        settings,
                        global,
                        plan,
                    } => set::build::run(
                        settings,
                        &Options {
                            global: *global,
                            dry_run: plan.dry_run,
                            ..options.clone()
                        },
                        shell,
                    ),
                };
            }
            // ROS_DOMAIN_ID, RMW_IMPLEMENTATION, ROS_LOCALHOST_ONLY.
            let given = [domain_id, rmw, localhost_only].map(|option| Given::parse(option.clone()));
            // Its `--global` names the files of the machine, not a rbm.toml.
            let mut options = options.clone();
            options.global = *global;
            set::run(&given, &options, shell)
        }
        Commands::Install { services, .. } => units::install(options, shell, services),
        Commands::Apply { services, .. } => units::apply(options, shell, services),
        Commands::Update { services, .. } => units::update(options, shell, services),
        Commands::Uninstall { services, .. } => units::uninstall(options, shell, services),
        Commands::Start { services, .. } => lifecycle::start(options, shell, services),
        Commands::Stop { services, .. } => lifecycle::stop(options, shell, services),
        Commands::Restart { services, .. } => lifecycle::restart(options, shell, services),
        Commands::Enable { services, .. } => lifecycle::enable(options, shell, services),
        Commands::Disable { services, .. } => lifecycle::disable(options, shell, services),
        Commands::Status {
            services,
            long,
            machine,
            json,
            ..
        } => status::run(options, shell, services, *long, *machine, *json),
        Commands::Logs {
            services,
            recent,
            lines,
            ..
        } => logs::run(options, shell, services, *recent, *lines),
        Commands::List { machine, .. } => list::run(options, shell, *machine),
        Commands::Prune { .. } => units::prune(options, shell),
        Commands::Submodule { command, .. } => submodule::run(command.as_ref(), options, shell),
    }
}

/// The file a command acts on: the one selected on the command line, or the
/// nearest one.
pub(super) fn selected(options: &Options, shell: &Shell) -> CliResult<Workspace> {
    let workspace = if let Some(path) = &options.config {
        Workspace::open(path)?
    } else if options.global {
        open_or_hint(Path::new(SYSTEM_FILE), "rbm init --global")?
    } else if options.user {
        let Account { home, .. } = current_account()?;
        open_or_hint(&home.join(FILE_NAME), "rbm init --user")?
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
    Ok(workspace)
}

/// The family a command works on: the file selected on the command line, or
/// the nearest one, with what the files around it register.
pub(super) fn locate(options: &Options, shell: &Shell) -> CliResult<Family> {
    let workspace = selected(options, shell)?;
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

/// A session over the manager of the family: systemd, or launchd.
fn session<'a>(shell: &'a Shell, options: &Options, manager: Box<dyn Manager + 'a>) -> Session<'a> {
    Session {
        shell,
        manager,
        prompts: Prompts::new(shell, options.force, options.dry_run),
        include_manual: options.all,
        chosen: false,
    }
}

/// The manager of `flavour`, over the directories the family writes to:
/// systemd through `systemctl`, launchd through `launchctl`.
fn manager<'a>(
    shell: &'a Shell,
    options: &Options,
    directories: Vec<PathBuf>,
    flavour: Flavour,
) -> Box<dyn Manager + 'a> {
    match flavour {
        Flavour::Systemd => Box::new(Systemd::new(shell, options.verbose, options.dry_run)),
        Flavour::Launchd => Box::new(Launchd::new(
            shell,
            options.verbose,
            options.dry_run,
            directories,
        )),
    }
}

/// Changing system services is root's business. A dry run changes nothing,
/// and is anyone's.
fn require_root(options: &Options, shell: &Shell, action: &str, flavour: Flavour) -> CliResult<()> {
    if options.dry_run {
        return Ok(());
    }
    // A stand-in for the manager means a test, which runs as whoever starts it.
    if is_root() || std::env::var_os(flavour.stand_in()).is_some_and(|value| !value.is_empty()) {
        shell.verbose_status("Running", format!("as root for `{action}`"));
        return Ok(());
    }
    // Where there is no such manager on the machine, root would get no
    // further: no password is asked for.
    let refused = CliError::with_help(
        format!("`rbm {action}` changes system services, which needs root"),
        "rerun it with sudo".to_string(),
    );
    if root::find(flavour.program()).is_none() {
        return Err(refused);
    }
    root::require(shell, refused)
}

/// The journal of the services is root's, or a group's. Where this user may
/// not read it, root is asked for as by [`require_root`]; where there is no
/// journal, there is nothing for root to read either.
fn require_journal(shell: &Shell, action: &str) -> CliResult<()> {
    // A stand-in for journalctl means a test, which runs as whoever starts it.
    if is_root() || std::env::var_os("RBM_JOURNALCTL").is_some_and(|value| !value.is_empty()) {
        return Ok(());
    }
    // Where there is no journalctl, that is said when it is run.
    if systemd::system_journal_readable() != Some(false) || root::find("journalctl").is_none() {
        return Ok(());
    }
    root::require(
        shell,
        CliError::with_help(
            format!("`rbm {action}` reads the journal of the machine, which needs root"),
            "rerun it with sudo, or join the group `systemd-journal`".to_string(),
        ),
    )
}

/// A file rbm writes is the business of whoever may write it. Where that is
/// root alone, root is asked for as by [`require_root`], before the first
/// question: the command starts over as root.
fn require_writable(options: &Options, shell: &Shell, path: &Path) -> CliResult<()> {
    if options.dry_run || is_root() || writable(path) {
        return Ok(());
    }
    root::require(
        shell,
        CliError::with_help(
            format!("writing {} needs root", path.display()),
            "rerun it with sudo".to_string(),
        ),
    )
}

/// Whether this user may write `path`: the file itself, or the nearest
/// directory there is while there is none.
fn writable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;

    let mut target = path;
    while !target.exists() {
        match target.parent() {
            Some(parent) => target = parent,
            None => return false,
        }
    }
    let Ok(path) = std::ffi::CString::new(target.as_os_str().as_bytes()) else {
        return false;
    };
    let mode = if target.is_dir() {
        libc::W_OK | libc::X_OK
    } else {
        libc::W_OK
    };
    // SAFETY: access reads the path up to its end, and changes nothing.
    unsafe { libc::access(path.as_ptr(), mode) == 0 }
}

/// A command that changes what the service manager runs: root, and files that may be
/// run as root. What needs no root comes first, so that a wrong file or a
/// wrong name is told without a password being asked for; `plan` is made once
/// more as root. With services named, the session is told so, and they are
/// acted on whatever `start` and `stop` say.
fn changing<T>(
    options: &Options,
    shell: &Shell,
    action: &str,
    requested: &[String],
    plan: impl Fn(&Family) -> CliResult<T>,
    operation: impl FnOnce(&Session, &Family, T) -> CliResult<()>,
) -> CliResult<()> {
    changing_when(
        options,
        shell,
        action,
        requested,
        plan,
        |_, _, _| true,
        operation,
    )
}

/// As [`changing`], for a command that may find its work done: `for_root`
/// says of the plan whether anything is left that needs root, and where
/// nothing is, no password is asked for.
fn changing_when<T>(
    options: &Options,
    shell: &Shell,
    action: &str,
    requested: &[String],
    plan: impl Fn(&Family) -> CliResult<T>,
    for_root: impl Fn(&Family, &T, &dyn Manager) -> bool,
    operation: impl FnOnce(&Session, &Family, T) -> CliResult<()>,
) -> CliResult<()> {
    let family = locate(options, shell)?;
    // Its files are for one manager: the one asked, and the one run.
    let flavour = family.flavour()?;
    let plan = plan(&family)?;
    // A file root would not run is told before the password, by the rule of
    // root, which holds without it as well.
    for workspace in &family.tree {
        config::trusted(&workspace.path)?;
    }
    let directories = family.unit_dirs();
    if for_root(
        &family,
        &plan,
        manager(shell, options, directories.clone(), flavour).as_ref(),
    ) {
        require_root(options, shell, action, flavour)?;
    }
    let mut session = session(
        shell,
        options,
        manager(shell, options, directories, flavour),
    );
    session.chosen = !requested.is_empty();
    operation(&session, &family, plan)
}

/// An exit code of a program that was run as it was, such as `systemctl
/// status`, `launchctl print` or `colcon build`: zero is success, anything
/// else is passed on for scripts.
pub(super) fn pass_on(code: i32) -> CliResult<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(CliError::reported(code))
    }
}

/// Where the files of rbm's are on this machine, and the manager they are
/// for: those that the file in reach chose for its own, and the directory of
/// its manager; with none in reach, those of the manager of the machine.
/// `--machine` and `prune` look through them.
fn machine(options: &Options, shell: &Shell) -> CliResult<(Vec<PathBuf>, Flavour)> {
    let family = if options.config.is_some() || options.user || options.global {
        Some(locate(options, shell)?)
    } else if let Some(workspace) = Workspace::above(&current_directory()?)? {
        Some(Family::from(workspace)?)
    } else {
        None
    };
    let flavour = match &family {
        Some(family) => family.flavour()?,
        None => Flavour::machine(),
    };
    let own = match flavour {
        Flavour::Systemd => DEFAULT_UNIT_DIR,
        Flavour::Launchd => DEFAULT_PLIST_DIR,
    };
    let mut directories = vec![PathBuf::from(own)];
    if let Some(family) = family {
        directories.extend(family.unit_dirs());
    }
    directories.sort();
    directories.dedup();
    Ok((directories, flavour))
}
