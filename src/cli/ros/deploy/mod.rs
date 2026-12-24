//! Deploying workspaces: writing the unit files, starting them, bringing
//! systemd in line with the files, and taking everything down again.
//!
//! Two settings on a service keep it out of the commands that take no names:
//! `start = "manual"` ("start this only on demand") and `stop = "manual"`
//! ("keep this running"). Both give way to `--all`, and to the service being
//! named on the command line.
//!
//! [`self::unit`] turns a service into a unit file, and reads back what rbm
//! wrote into one; [`registry`] says which units on the machine are rbm's,
//! and [`systemd`] spells out the calls to `systemctl`.

pub(super) mod registry;
pub(super) mod systemd;
pub(super) mod unit;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::config::{Family, Policy, Unit, Workspace};
use crate::cli::ros::terminal::diff::unified;
use crate::cli::ros::terminal::prompt::Prompts;
use crate::cli::shell::Shell;

use registry::Registry;
use systemd::Systemd;

/// Everything the operations need around them.
pub struct Session<'a> {
    pub shell: &'a Shell,
    pub systemd: Systemd<'a>,
    pub prompts: Prompts<'a>,
    /// Include the services kept out of the group by `start` or `stop`.
    pub include_manual: bool,
    /// The services were named on the command line, as `start` and `stop`
    /// name theirs: what `start = "manual"` and `stop = "manual"` keep out of
    /// a group does not keep a named service from being started or taken
    /// down. A kept-running service is still asked about when its unit
    /// changes.
    pub chosen: bool,
}

/// What came out of writing the unit files.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Installed {
    /// Every service whose unit file is in place, started or not.
    pub units: Vec<String>,
    /// To enable for boot and start now.
    pub enable_now: Vec<String>,
    /// To start only: `enable = false`.
    pub start_only: Vec<String>,
    /// To restart: kept running by `stop = "manual"`, but their unit changed.
    pub restart: Vec<String>,
    /// To enable for boot only: unchanged, and kept running.
    pub enable_only: Vec<String>,
    /// Installed but not started: `start = "manual"`.
    pub deferred_start: Vec<String>,
    /// Not installed: a setup script is missing, or a file was in the way.
    pub skipped: Vec<String>,
}

impl Installed {
    /// The units that `apply` starts or restarts.
    fn started(&self) -> usize {
        self.enable_now.len() + self.start_only.len() + self.restart.len()
    }
}

/// The services of a tree, filled in.
pub fn units(tree: &[Workspace]) -> Vec<Unit> {
    tree.iter().flat_map(Workspace::units).collect()
}

/// Whether a unit takes part in the commands that take no names.
///
/// - `start`, `enable`: not those with `start = "manual"`
/// - `stop`, `disable`: not those with `stop = "manual"`
/// - `restart`: neither
pub fn in_group(unit: &Unit, guard: Guard) -> bool {
    match guard {
        Guard::Start => unit.start == Policy::Auto,
        Guard::Stop => unit.stop == Policy::Auto,
        Guard::Restart => unit.start == Policy::Auto && unit.stop == Policy::Auto,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guard {
    Start,
    Stop,
    Restart,
}

pub fn join(units: &[String]) -> String {
    units.join(" ")
}

/// `it` or `them`, as one unit or many reads.
fn them(units: &[String]) -> &'static str {
    if units.len() == 1 { "it" } else { "them" }
}

/// `its` or `their`, as one unit or many reads.
fn their(units: &[String]) -> &'static str {
    if units.len() == 1 { "its" } else { "their" }
}

/// Whether a service runs where its file says: `dir` is a directory. One this
/// process may not look into is taken as one, and root looks again.
pub fn check_directory(unit: &Unit) -> CliResult<()> {
    match std::fs::metadata(&unit.directory) {
        Ok(metadata) if metadata.is_dir() => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => Ok(()),
        _ => Err(CliError::with_help(
            format!(
                "the directory of {} is not a directory: {}",
                unit.unit,
                unit.directory.display()
            ),
            "fix `dir` in the config, or create the directory".to_string(),
        )),
    }
}

/// Write the unit files and reload systemd; nothing is started.
pub fn install(session: &Session, units: &[Unit]) -> CliResult<Installed> {
    let mut installed = Installed::default();
    let mut wrote = false;
    for unit in units {
        check_directory(unit)?;
        let missing: Vec<PathBuf> = unit
            .setup
            .iter()
            .filter(|script| !script.is_file())
            .cloned()
            .collect();
        if !missing.is_empty() {
            for script in &missing {
                session
                    .shell
                    .warning(format!("setup script not found: {}", script.display()));
            }
            session.shell.warning(format!(
                "skipping {}: if it runs a package installed with ROS, give the service its own `setup`; if it needs this workspace, build the workspace first",
                unit.unit
            ));
            installed.skipped.push(unit.unit.clone());
            continue;
        }

        let unit_file = unit_file(unit);
        let content = unit::render(unit);

        // A service that is kept running is left alone unless its unit file
        // would change; then it takes a stop to put the change in place.
        let mut changed = false;
        if unit.stop == Policy::Manual && !session.include_manual && unit_file.is_file() {
            if std::fs::read_to_string(&unit_file).is_ok_and(|deployed| deployed == content) {
                session.shell.status(
                    "Unchanged",
                    format!("{} (stop = \"manual\"), left running", unit.unit),
                );
                installed.units.push(unit.unit.clone());
                if unit.enable {
                    installed.enable_only.push(unit.unit.clone());
                }
                continue;
            }
            session.shell.note(format!(
                "{} is kept running (stop = \"manual\"), but its configuration changed",
                unit.unit
            ));
            if !session.prompts.yes_no("Stop and reinstall it?", true)? {
                session.shell.status(
                    "Unchanged",
                    format!("{} (stop = \"manual\"), left as it is", unit.unit),
                );
                installed.units.push(unit.unit.clone());
                if unit.enable {
                    installed.enable_only.push(unit.unit.clone());
                }
                continue;
            }
            changed = true;
        }

        if !confirm_replacement(session, &unit_file, unit, &content)? {
            installed.skipped.push(unit.unit.clone());
            continue;
        }
        write_unit(session, &unit_file, &content, &unit.unit)?;
        wrote = true;

        installed.units.push(unit.unit.clone());
        if session.include_manual || session.chosen || unit.start == Policy::Auto {
            if unit.enable {
                installed.enable_now.push(unit.unit.clone());
            } else {
                installed.start_only.push(unit.unit.clone());
            }
        } else {
            installed.deferred_start.push(unit.unit.clone());
        }
        if changed {
            installed.restart.push(unit.unit.clone());
        }
    }

    if wrote {
        session.systemd.daemon_reload()?;
    }
    if !installed.deferred_start.is_empty() {
        session.shell.note(format!(
            "installed but not started (start = \"manual\"): {}",
            join(&installed.deferred_start)
        ));
    }
    if !installed.skipped.is_empty() {
        session
            .shell
            .warning(format!("not installed: {}", join(&installed.skipped)));
    }
    Ok(installed)
}

/// Install, then bring the services up the way the files describe.
pub fn apply(session: &Session, units: &[Unit]) -> CliResult<()> {
    let installed = install(session, units)?;
    // On a dry run the planned commands say everything there is to say.
    let live = !session.systemd.is_dry_run();

    if !installed.enable_now.is_empty() {
        if live {
            session.shell.status(
                "Enabling",
                format!(
                    "{} for boot, and starting {}",
                    join(&installed.enable_now),
                    them(&installed.enable_now)
                ),
            );
        }
        session.systemd.enable_now(&installed.enable_now)?;
    }
    if !installed.enable_only.is_empty() {
        if live {
            session.shell.status(
                "Enabling",
                format!(
                    "{} for boot only: stop = \"manual\" keeps {} running",
                    join(&installed.enable_only),
                    them(&installed.enable_only)
                ),
            );
        }
        session.systemd.enable(&installed.enable_only)?;
    }
    if !installed.start_only.is_empty() {
        if live {
            session.shell.status(
                "Starting",
                format!(
                    "{} without enabling {} on boot",
                    join(&installed.start_only),
                    them(&installed.start_only)
                ),
            );
        }
        session.systemd.start(&installed.start_only)?;
    }
    if !installed.restart.is_empty() {
        if live {
            session.shell.status(
                "Restarting",
                format!(
                    "{}: {} configuration changed",
                    join(&installed.restart),
                    their(&installed.restart)
                ),
            );
        }
        session.systemd.restart(&installed.restart)?;
    }

    if !live {
        session
            .shell
            .status("Finished", "dry run: nothing was changed");
        return Ok(());
    }
    let kept = installed
        .units
        .len()
        .saturating_sub(installed.started() + installed.deferred_start.len());
    session.shell.status(
        "Finished",
        format!(
            "{} started, {} installed on demand, {} kept running",
            installed.started(),
            installed.deferred_start.len(),
            kept
        ),
    );
    if !installed.start_only.is_empty() {
        session.shell.note(format!(
            "{} will not start on boot (enable = false)",
            join(&installed.start_only)
        ));
    }
    Ok(())
}

/// Bring systemd in line with the files: stop what it deployed before, remove
/// what the files no longer define, then apply. Of the services named, only
/// they are stopped and applied, and what the files no longer define is left
/// for an update of the whole workspace.
pub fn update(session: &Session, family: &Family, chosen: &[Unit], whole: bool) -> CliResult<()> {
    let registry = Registry::read(&family.unit_dirs());
    let mut previous: Vec<String> = family
        .tree
        .iter()
        .flat_map(|workspace| registry.from(&workspace.key()))
        .collect();
    if !whole {
        previous.retain(|unit| chosen.iter().any(|named| &named.unit == unit));
    }

    // A service whose setup script is missing stays as it is, running or not.
    let ready: Vec<String> = chosen
        .iter()
        .filter(|unit| unit.setup.iter().all(|script| script.is_file()))
        .map(|unit| unit.unit.clone())
        .collect();
    let guarded: Vec<String> = chosen
        .iter()
        .filter(|unit| unit.stop == Policy::Manual && !session.include_manual)
        .map(|unit| unit.unit.clone())
        .collect();

    let stop_before: Vec<String> = previous
        .iter()
        .filter(|unit| ready.contains(unit) && !guarded.contains(unit))
        .cloned()
        .collect();
    if !stop_before.is_empty() {
        session.shell.status(
            "Stopping",
            format!(
                "{} before updating {}",
                join(&stop_before),
                them(&stop_before)
            ),
        );
        let mut arguments = vec!["stop", "--"];
        arguments.extend(stop_before.iter().map(String::as_str));
        session
            .systemd
            .run_leniently(&session.systemd.systemctl_path(), &arguments);
    }

    if whole {
        let stale: Vec<String> = previous
            .iter()
            .filter(|previous| !chosen.iter().any(|unit| &unit.unit == *previous))
            .cloned()
            .collect();
        if stale.is_empty() {
            session
                .shell
                .verbose_status("Checked", "no stale units belong to these files");
        } else {
            remove(
                session,
                &family.unit_dirs(),
                &stale,
                "no longer in the config",
            )?;
        }
    }

    apply(session, chosen)
}

/// Stop, disable and remove the services. A service that is kept running
/// stays unless `--all` was given, or it is among the services named.
pub fn uninstall(session: &Session, units: &[Unit]) -> CliResult<()> {
    let kept: Vec<String> = units
        .iter()
        .filter(|unit| unit.stop == Policy::Manual && !session.include_manual && !session.chosen)
        .map(|unit| unit.unit.clone())
        .collect();
    let removed: Vec<String> = units
        .iter()
        .filter(|unit| !kept.contains(&unit.unit))
        .map(|unit| unit.unit.clone())
        .collect();

    if units.is_empty() {
        session.shell.note("there are no services to uninstall");
        return Ok(());
    }
    if removed.is_empty() {
        session.shell.note(format!(
            "nothing to uninstall: every service is kept running (stop = \"manual\"): {}",
            join(&kept)
        ));
        return Ok(());
    }
    if !kept.is_empty() {
        session
            .shell
            .note(format!("keeping {} (stop = \"manual\")", join(&kept)));
    }

    let directories = directories(units);
    session.systemd.disable_now(&removed);
    for unit in &removed {
        remove_unit_file(session, &directories, unit)?;
    }
    session.systemd.daemon_reload()?;
    session.systemd.reset_failed();
    if session.systemd.is_dry_run() {
        // The planned commands have said everything there is to say.
        session
            .shell
            .status("Finished", "dry run: nothing was changed");
    } else {
        session
            .shell
            .status("Finished", format!("uninstalled {}", join(&removed)));
    }
    Ok(())
}

/// Stop, disable and remove units that these files no longer define.
fn remove(
    session: &Session,
    directories: &[PathBuf],
    units: &[String],
    why: &str,
) -> CliResult<()> {
    session
        .shell
        .status("Removing", format!("{}: {why}", join(units)));
    session.systemd.disable_now(units);
    for unit in units {
        remove_unit_file(session, directories, unit)?;
    }
    session.systemd.daemon_reload()?;
    session.systemd.reset_failed();
    Ok(())
}

/// Take down the units whose `rbm.toml` is gone, once that is confirmed.
pub fn prune(
    session: &Session,
    directories: &[PathBuf],
    units: &[(String, PathBuf)],
) -> CliResult<()> {
    if units.is_empty() {
        session
            .shell
            .note("nothing to prune: every unit of rbm's still has its rbm.toml");
        return Ok(());
    }
    session.shell.status(
        "Pruning",
        format!(
            "{} unit{} whose rbm.toml is gone",
            units.len(),
            if units.len() == 1 { "" } else { "s" }
        ),
    );
    // The names in one column, so that where each comes from lines up; a unit
    // name is ASCII, so its length is its width.
    let width = units.iter().map(|(unit, _)| unit.len()).max().unwrap_or(0);
    for (unit, origin) in units {
        session
            .shell
            .result(format!("{unit:<width$}  from {}", origin.display()));
    }
    if !session
        .prompts
        .yes_no("Stop, disable and remove them?", true)?
    {
        session.shell.note("nothing was pruned");
        return Ok(());
    }
    let names: Vec<String> = units.iter().map(|(unit, _)| unit.clone()).collect();
    if session.systemd.is_dry_run() {
        session
            .shell
            .status("Planned", format!("remove {}", join(&names)));
        return Ok(());
    }
    session.systemd.disable_now(&names);
    for unit in &names {
        remove_unit_file(session, directories, unit)?;
    }
    session.systemd.daemon_reload()?;
    session.systemd.reset_failed();
    session
        .shell
        .status("Finished", format!("pruned {}", join(&names)));
    Ok(())
}

/// The directories the units live in, whichever file declares them.
pub fn directories(units: &[Unit]) -> Vec<PathBuf> {
    let mut directories: Vec<PathBuf> = Vec::new();
    for unit in units {
        if let Some(directory) = unit_file(unit).parent() {
            let directory = directory.to_path_buf();
            if !directories.contains(&directory) {
                directories.push(directory);
            }
        }
    }
    directories
}

pub fn unit_file(unit: &Unit) -> PathBuf {
    unit_file_in(&unit.unit_dir, &unit.unit)
}

fn unit_file_in(directory: &Path, unit: &str) -> PathBuf {
    directory.join(unit)
}

fn remove_unit_file(session: &Session, directories: &[PathBuf], unit: &str) -> CliResult<()> {
    let unit_file = directories
        .iter()
        .map(|directory| unit_file_in(directory, unit))
        .find(|path| path.exists());
    let Some(unit_file) = unit_file else {
        return Ok(());
    };
    if session.systemd.is_dry_run() {
        session
            .shell
            .status("Planned", format!("remove {}", unit_file.display()));
        return Ok(());
    }
    match std::fs::remove_file(&unit_file) {
        Ok(()) => session.shell.status("Removed", unit_file.display()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(anyhow::Error::new(error)
                .context(format!("could not remove {}", unit_file.display()))
                .into());
        }
    }
    Ok(())
}

fn write_unit(session: &Session, unit_file: &Path, content: &str, unit: &str) -> CliResult<()> {
    if session.systemd.is_dry_run() {
        session.shell.status(
            "Planned",
            format!("write {unit} to {}", unit_file.display()),
        );
        return Ok(());
    }
    if let Some(parent) = unit_file.parent() {
        std::fs::create_dir_all(parent).map_err(|error| denied(error, unit_file))?;
    }
    std::fs::write(unit_file, content).map_err(|error| denied(error, unit_file))?;
    std::fs::set_permissions(unit_file, std::fs::Permissions::from_mode(0o644)).map_err(
        |error| {
            anyhow::Error::new(error)
                .context(format!("could not set the mode of {}", unit_file.display()))
        },
    )?;
    session.shell.status("Writing", unit_file.display());
    Ok(())
}

fn denied(error: std::io::Error, path: &Path) -> CliError {
    if error.kind() == std::io::ErrorKind::PermissionDenied {
        CliError::with_help(
            format!("cannot write {}", path.display()),
            "deploying services needs root; rerun the command with sudo",
        )
    } else {
        anyhow::Error::new(error)
            .context(format!("could not write {}", path.display()))
            .into()
    }
}

/// Whether the unit file at `path` may give way to what `unit` describes.
///
/// A file rbm wrote and nobody touched is simply brought up to date. One
/// that was changed by hand is shown first, and one that rbm did not write,
/// or that another `rbm.toml` still claims, is only replaced on a yes.
fn confirm_replacement(
    session: &Session,
    path: &Path,
    unit: &Unit,
    content: &str,
) -> CliResult<bool> {
    let Ok(deployed) = std::fs::read_to_string(path) else {
        return Ok(true);
    };
    if deployed == content {
        return Ok(true);
    }
    let on_disk = unit::inspect(&deployed);
    let foreign = on_disk.origin.is_none();
    let claimed = on_disk
        .origin
        .as_ref()
        .is_some_and(|origin| origin.exists() && *origin != unit.origin);
    if !foreign && !claimed && on_disk.intact {
        return Ok(true);
    }
    let state = match (foreign, claimed) {
        (true, _) => "not written by rbm".to_string(),
        (false, true) => format!(
            "written from {}, which still exists",
            on_disk
                .origin
                .as_ref()
                .map_or_else(String::new, |path| path.display().to_string())
        ),
        _ => "edited by hand since rbm wrote it".to_string(),
    };

    if session.systemd.is_dry_run() {
        session.shell.status(
            "Planned",
            format!("replace {}, which was {}", unit.unit, state),
        );
        return Ok(true);
    }
    if session.prompts.will_ask() {
        session
            .shell
            .warning(format!("{} was {}", unit.unit, state));
        session.shell.diagnostic(unified(
            &deployed,
            content,
            &format!("On disk now ({})", unit.unit),
            &format!("What rbm.toml describes ({})", unit.unit),
        ));
    }
    let replace = session
        .prompts
        .yes_no("Replace it?", !foreign && !claimed)?;
    if replace && !session.prompts.will_ask() {
        session
            .shell
            .warning(format!("{} was {}; replacing it", unit.unit, state));
    } else if !replace {
        session
            .shell
            .note(format!("not writing {}: it was {}", unit.unit, state));
    }
    Ok(replace)
}

#[cfg(test)]
pub(crate) mod tests;
