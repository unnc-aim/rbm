//! The commands, and what they share: the file a command works on, and how it
//! gets to root.
//!
//! One file per command: [`init`], [`add`], [`build`], [`set`], [`status`],
//! [`logs`], [`list`] and [`doctor`]. The ones that are a few lines each sit
//! together:
//! [`lifecycle`] has `start`, `stop`, `restart`, `enable` and `disable`, and
//! [`units`] has `install`, `apply`, `uninstall` and `prune`.
//! [`submodule`] is a command with subcommands of its own, one file each.

pub(in crate::cli) mod add;
pub(in crate::cli) mod build;
mod doctor;
mod init;
mod lifecycle;
mod list;
mod logs;
pub(in crate::cli) mod set;
mod status;
pub(in crate::cli) mod submodule;
mod units;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use clap::ValueEnum;

use crate::cli::args::{Commands, CompletionCommand, Given, Options, SetCommand};
use crate::cli::completions::{self, Account, current_account};
use crate::cli::error::{CliError, CliResult};
use crate::cli::root::{self, is_root};
use crate::cli::ros::config::{
    self, DEFAULT_PLIST_DIR, DEFAULT_UNIT_DIR, FILE_NAME, Family, Flavour, SYSTEM_FILE, Workspace,
};
use crate::cli::ros::deploy::launchd::Launchd;
use crate::cli::ros::deploy::systemd::{self, Systemd};
use crate::cli::ros::deploy::{self, Manager, Session};
use crate::cli::ros::terminal::prompt::Prompts;
use crate::cli::shell::{ColorChoice, DIVIDER, Shell};
use crate::cli::upgrade;

pub(super) fn run(command: &Commands, options: &Options, shell: &Shell) -> CliResult<()> {
    match command {
        Commands::Init { minimal, demo, .. } => init::run(*minimal, *demo, options, shell),
        Commands::Build {
            services, colcon, ..
        } => build::run(options, shell, services, colcon),
        Commands::Add {
            target,
            all_packages,
            external,
            apply,
            list,
            choices,
            ..
        } => add::run(
            add::Order {
                target: target.as_deref(),
                all_packages: *all_packages,
                external: *external,
                apply: *apply,
                list: *list,
                choices,
            },
            options,
            shell,
        ),
        Commands::Set {
            command,
            recommended,
            global,
            force,
            dry_run,
        } => {
            // The options of `rbm set` alone go before a subcommand as well.
            let mut own = options.clone();
            own.global = *global;
            own.force = *force;
            own.dry_run = *dry_run;
            match command {
                None => set::panel::run(*recommended, &own, shell),
                Some(SetCommand::Ros2 {
                    domain_id,
                    rmw,
                    localhost_only,
                    global: own_global,
                    confirm: own_confirm,
                }) => {
                    no_other(*recommended, "ros2")?;
                    let given =
                        [domain_id, rmw, localhost_only].map(|option| Given::parse(option.clone()));
                    own.global |= *own_global;
                    own.force |= own_confirm.force;
                    own.dry_run |= own_confirm.dry_run;
                    set::run(&given, &own, shell)
                }
                Some(SetCommand::Completion { command }) => {
                    no_other(*recommended, "completion")?;
                    // Its `--global` names the files of the machine, not a rbm.toml.
                    let mut command = command.clone();
                    match &mut command {
                        CompletionCommand::Install {
                            global: own, user, ..
                        }
                        | CompletionCommand::Uninstall {
                            global: own, user, ..
                        } => {
                            // `--user` after the subcommand wins over it.
                            if *user {
                                *own = false;
                            } else {
                                *own |= *global;
                            }
                        }
                        CompletionCommand::Generate { .. } => {}
                    }
                    completions::run(&command, shell)
                }
                Some(SetCommand::Colcon {
                    settings,
                    global: own_global,
                    plan,
                }) => {
                    no_other(*recommended, "colcon")?;
                    own.global |= *own_global;
                    own.dry_run |= plan.dry_run;
                    set::colcon::run(settings, &own, shell)
                }
                Some(SetCommand::Catkin {
                    settings,
                    config,
                    user: own_user,
                    global: own_global,
                    plan,
                }) => {
                    no_other(*recommended, "catkin")?;
                    // One workspace is configured, never a user or the machine.
                    if own.user || own.global || *own_user || *own_global {
                        return Err(CliError::with_help(
                            "`rbm set catkin` configures the catkin of one workspace",
                            "name its rbm.toml with `--config FILE`".to_string(),
                        ));
                    }
                    own.config = config.clone();
                    own.dry_run |= plan.dry_run;
                    set::catkin::run(settings, &own, shell)
                }
                Some(SetCommand::Wsl { confirm }) => {
                    no_other(*recommended, "wsl")?;
                    own.force |= confirm.force;
                    own.dry_run |= confirm.dry_run;
                    set::wsl::run(&own, shell)
                }
            }
        }
        Commands::Install {
            services, build, ..
        } => units::install(options, shell, services, build),
        Commands::Apply {
            services,
            build,
            wait,
            ..
        } => units::apply_waiting(options, shell, services, *wait, build),
        Commands::Uninstall { services, .. } => units::uninstall(options, shell, services),
        Commands::Start {
            services, build, ..
        } => lifecycle::start(options, shell, services, build),
        Commands::Stop { services, .. } => lifecycle::stop(options, shell, services),
        Commands::Restart {
            services, build, ..
        } => lifecycle::restart(options, shell, services, build),
        Commands::Enable { services, .. } => lifecycle::enable(options, shell, services),
        Commands::Disable { services, .. } => lifecycle::disable(options, shell, services),
        Commands::Status {
            services,
            long,
            machine,
            json,
            watch,
            check,
            ..
        } => status::run(
            options,
            shell,
            services,
            status::How {
                long: *long,
                machine: *machine,
                json: *json,
                watch: *watch,
                check: *check,
            },
        ),
        Commands::Logs {
            services,
            recent,
            lines,
            ..
        } => logs::run(options, shell, services, *recent, *lines),
        Commands::List { machine, .. } => list::run(options, shell, *machine),
        Commands::Prune { .. } => units::prune(options, shell),
        Commands::Submodule { command, .. } => submodule::run(command.as_ref(), options, shell),
        Commands::Upgrade {
            releases,
            beta,
            release,
            plan,
        } => upgrade::run(releases.as_deref(), *beta, *release, plan.dry_run, shell),
        Commands::Doctor { json, .. } => doctor::run(options, shell, *json),
    }
}

/// `--recommended` is `rbm set` without its panel: it sets everything at
/// once, and a subcommand says to do one thing.
fn no_other(recommended: bool, subcommand: &str) -> CliResult<()> {
    if recommended {
        return Err(CliError::with_help(
            "`rbm set --recommended` takes no subcommand",
            format!(
                "it sets everything at once; the options of `rbm set {subcommand}` go after its name"
            ),
        ));
    }
    Ok(())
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
        cache: None,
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
/// and is anyone's. `carried` goes to the run as root beyond the arguments of
/// this one, for what the environment does not hand on.
fn require_root(
    options: &Options,
    shell: &Shell,
    action: &str,
    flavour: Flavour,
    carried: Vec<OsString>,
) -> CliResult<()> {
    if options.dry_run {
        return Ok(());
    }
    // Where systemd is not running, root would get no further, and nothing is
    // written: said before any password, with what to do about it.
    if flavour == Flavour::Systemd && !systemd::running() {
        return Err(systemd::absent());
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
    root::require_with(shell, refused, carried)
}

/// The journal of the services is root's, or a group's. Where this user may
/// not read it, root is asked for as by [`require_root`], and told how the
/// password is spared for good; where there is no journal, there is nothing
/// for root to read either.
fn require_journal(shell: &Shell, action: &str) -> CliResult<()> {
    // A stand-in for journalctl means a test, which runs as whoever starts it.
    if is_root() || std::env::var_os("RBM_JOURNALCTL").is_some_and(|value| !value.is_empty()) {
        return Ok(());
    }
    // Where systemd is not running, root would read nothing either: the
    // command says so, without a password.
    if !systemd::running() {
        return Err(systemd::absent());
    }
    // Where there is no journalctl, that is said when it is run.
    if systemd::system_journal_readable() != Some(false) || root::find("journalctl").is_none() {
        return Ok(());
    }
    // How the password is spared for good, said before `sudo` asks, and only
    // where this user is not in the group that reads the journal already.
    let spared = root::spared_by_group("systemd-journal");
    let notes: Vec<&str> = ["needs root to read the journal, elevating"]
        .into_iter()
        .chain(spared.as_deref())
        .collect();
    root::require_saying(
        shell,
        CliError::with_help(
            format!("`rbm {action}` reads the journal of the machine, which needs root"),
            "rerun it with sudo, or join the group `systemd-journal`".to_string(),
        ),
        &notes,
    )
}

/// A file rbm writes is the business of whoever may write it. Where that is
/// root alone, root is asked for as by [`require_root`], before the first
/// question: the command starts over as root.
pub(in crate::cli::ros) fn require_writable(
    options: &Options,
    shell: &Shell,
    path: &Path,
) -> CliResult<()> {
    if options.dry_run || may_write(path) {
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

/// Whether `path` may be written as things stand: root may write anything,
/// and anyone else what [`writable`] says.
pub(in crate::cli::ros) fn may_write(path: &Path) -> bool {
    is_root() || writable(path)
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

/// A command that changes what the service manager runs: root, and files that
/// may be run as root. What needs no root comes first, so that a wrong file or
/// a wrong name is told without a password being asked for; `plan` is made once
/// more as root, and comes back with what the run as root is given beyond the
/// arguments of this one, for what the environment does not hand on. With
/// services named, the session is told so, and they are acted on whatever
/// `start` and `stop` say. `for_root` says of the plan whether anything is left
/// that needs root, and where nothing is, no password is asked for.
fn changing_when<T>(
    options: &Options,
    shell: &Shell,
    action: &str,
    services: &[String],
    plan: impl Fn(&Family) -> CliResult<(T, Vec<OsString>)>,
    for_root: impl Fn(&Family, &T, &dyn Manager) -> bool,
    operation: impl FnOnce(&Session, &Family, T) -> CliResult<()>,
) -> CliResult<()> {
    let family = locate(options, shell)?;
    // Its files are for one manager: the one asked, and the one run.
    let flavour = family.flavour()?;
    let (plan, carried) = plan(&family)?;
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
        require_root(options, shell, action, flavour, carried)?;
    }
    let mut session = session(
        shell,
        options,
        manager(shell, options, directories, flavour),
    );
    session.chosen = !services.is_empty();
    operation(&session, &family, plan)
}

/// Stop `units` before a build that runs as this user: root's business, as by
/// `rbm stop`. As root, or under a stand-in for the manager, the manager is
/// asked from here; otherwise `rbm stop` runs as root through `sudo`, for the
/// same file, and this process waits for it: the command cannot start over as
/// root, as a build as root would make root the owner of what it built.
pub(super) fn stop_for_build(
    options: &Options,
    shell: &Shell,
    family: &Family,
    units: &[String],
) -> CliResult<()> {
    as_root(
        options,
        shell,
        family,
        units,
        CliError::with_help(
            format!("stopping {} for the build needs root", deploy::join(units)),
            "run it on a terminal, where sudo asks for the password, or build as they run with `--no-stop`"
                .to_string(),
        ),
        "stop",
        |manager| {
            shell.status("Stopping", deploy::join(units));
            manager.stop(units)
        },
    )
}

/// Start again what a build stopped, as `rbm start` does: the build of
/// `rbm build` has no run as root of its own to do it. Asked as
/// [`stop_for_build`] is.
pub(super) fn start_again(
    options: &Options,
    shell: &Shell,
    family: &Family,
    units: &[String],
) -> CliResult<()> {
    if units.is_empty() {
        return Ok(());
    }
    as_root(
        options,
        shell,
        family,
        units,
        CliError::with_help(
            format!(
                "starting {} again after the build needs root",
                deploy::join(units)
            ),
            format!("run `rbm start {}` with sudo", deploy::join(units)),
        ),
        "start",
        |manager| {
            shell.status(
                "Starting",
                format!("{}: stopped for the build", deploy::join(units)),
            );
            manager.start(units)
        },
    )
}

/// `act` on the manager as root: as root, or under a stand-in for it, from
/// this process; otherwise `rbm <command>` with `units` runs as root through
/// `sudo`, for the same file and with the same output, and its exit status is
/// this one's. `refused` is the error where root cannot be had.
fn as_root(
    options: &Options,
    shell: &Shell,
    family: &Family,
    units: &[String],
    refused: CliError,
    command: &str,
    act: impl FnOnce(&dyn Manager) -> CliResult<()>,
) -> CliResult<()> {
    let flavour = family.flavour()?;
    let manager = manager(shell, options, family.unit_dirs(), flavour);
    // Where systemd is not running, root would get no further: said before any
    // password, with what to do about it.
    if flavour == Flavour::Systemd && !systemd::running() {
        return Err(systemd::absent());
    }
    // A stand-in for the manager means a test, which runs as whoever starts it.
    if is_root() || std::env::var_os(flavour.stand_in()).is_some_and(|value| !value.is_empty()) {
        shell.verbose_status("Running", format!("as root for `{command}`"));
        return act(manager.as_ref());
    }
    if root::find(flavour.program()).is_none() {
        return Err(refused);
    }
    let mut arguments: Vec<OsString> = vec![command.into()];
    arguments.extend(units.iter().map(OsString::from));
    if let Some(config) = &options.config {
        arguments.extend(["--config".into(), config.as_os_str().to_owned()]);
    }
    if options.user {
        arguments.push("--user".into());
    }
    if options.global {
        arguments.push("--global".into());
    }
    if options.verbose {
        arguments.push("--verbose".into());
    }
    if options.quiet {
        arguments.push("--quiet".into());
    }
    if let Some(color) = options.color.to_possible_value()
        && options.color != ColorChoice::Auto
    {
        arguments.push(format!("--color={}", color.get_name()).into());
    }
    root::through(shell, refused, &["needs root, elevating"], arguments)
}

/// An exit code of a program that was run as it was, such as `systemctl
/// status`, `launchctl print` or `colcon build`: zero is success, anything
/// else is passed on for scripts.
pub(in crate::cli) fn pass_on(code: i32) -> CliResult<()> {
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
