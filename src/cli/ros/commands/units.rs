//! The commands that put the unit files of a workspace on the machine, bring
//! the manager in line with them, and take them down again: `install`, `apply`,
//! `uninstall` and `prune`. The first three act on the services named on the
//! command line, wherever of the family they are declared, or without a name
//! on every service.

use std::path::PathBuf;
use std::time::Duration;

use crate::cli::args::{Build, Options};
use crate::cli::error::CliResult;
use crate::cli::ros::config::{self, Family, Flavour, Unit};
use crate::cli::ros::deploy::{self, registry::Registry};
use crate::cli::shell::Shell;

use super::{build, changing_when, machine, manager, require_root, session};

/// `install`: the unit files written, nothing started. A unit file in place
/// as the file describes it is left as it is, and said to be unchanged; where
/// every one is, no password is asked for. With `--build`, what the services
/// run is built first, as `rbm build` does, and what it stopped is started
/// again, as install starts nothing else.
pub(super) fn install(
    options: &Options,
    shell: &Shell,
    requested: &[String],
    build: &Build,
) -> CliResult<()> {
    changing_when(
        options,
        shell,
        "install",
        requested,
        |family| {
            let units = selected(family, requested)?;
            let built = build::first(options, shell, family, requested, build, false)?;
            let carried = build.carried(&built.stopped);
            Ok(((units, built), carried))
        },
        |_, (units, built), _| deploy::anything_to_write(units) || !built.stopped.is_empty(),
        |session, _family, (units, built)| {
            let installed = deploy::install(session, &units, &built.stopped)?;
            if session.manager.is_dry_run() {
                return Ok(());
            }
            // Under launchd a file in place comes at the next boot by itself:
            // what was written is kept from it until `rbm apply`, which
            // enables what the file wants at boot.
            let launchd = session.manager.flavour() == Flavour::Launchd;
            let parked = &installed.written;
            if launchd {
                session.manager.park(parked)?;
            }
            // What the build stopped runs again, with what was just built;
            // nothing else is started.
            let back: Vec<String> = installed
                .stopped
                .iter()
                .chain(
                    built
                        .stopped
                        .iter()
                        .filter(|unit| !units.iter().any(|own| &own.unit == *unit)),
                )
                .cloned()
                .collect();
            if !back.is_empty() {
                session.shell.status(
                    "Starting",
                    format!("{}: stopped for the build", deploy::join(&back)),
                );
                session.manager.start(&back)?;
            }
            let count = installed.units.len();
            let file = if launchd { "plist" } else { "unit file" };
            // What was in place from an install before is said in the count.
            let already = match installed.unchanged.len() {
                0 => String::new(),
                n if n == count => " already".to_string(),
                n => format!(", {n} unchanged"),
            };
            // What starts the same services again is `rbm apply` with their
            // names, those in place.
            let names: String = if requested.is_empty() {
                String::new()
            } else {
                units
                    .iter()
                    .filter(|unit| installed.units.contains(&unit.unit))
                    .map(|unit| format!(" {}", unit.name))
                    .collect()
            };
            // What the build stopped was started, and is not among those not
            // started yet.
            let started = if installed.stopped.is_empty() {
                " yet".to_string()
            } else {
                format!(
                    " but {}, started again after the build",
                    deploy::join(&installed.stopped)
                )
            };
            session.shell.status(
                "Finished",
                format!(
                    "{count} {file}{} in place{already}, none started{started}; `rbm apply{names}` starts {}",
                    if count == 1 { "" } else { "s" },
                    if count == 1 { "it" } else { "them" }
                ),
            );
            if launchd && !parked.is_empty() {
                session.shell.note(format!(
                    "kept from the next boot until then: {}",
                    deploy::join(parked)
                ));
            }
            Ok(())
        },
    )
}

/// `apply`: the machine brought in line with the files. What they no longer
/// define is taken down, the unit files are written, and every service is
/// brought up the way its file describes it. A service that is up as its file
/// wants it already is left alone; where nothing is left to do, no password is
/// asked for. Of the services named, only they are applied, and nothing is
/// taken down. The services started are waited for as the file says. With
/// `--build`, what the services run is built first and restarted where it
/// still runs; what it stopped is started again.
pub(super) fn apply(options: &Options, shell: &Shell, requested: &[String]) -> CliResult<()> {
    apply_waiting(options, shell, requested, None, &Build::default())
}

/// `apply` with `--wait`: how long to wait for a started service to stay up,
/// in place of the `confirm_sec` of the file.
pub(super) fn apply_waiting(
    options: &Options,
    shell: &Shell,
    requested: &[String],
    wait: Option<u32>,
    build: &Build,
) -> CliResult<()> {
    let whole = requested.is_empty();
    changing_when(
        options,
        shell,
        "apply",
        requested,
        |family| {
            let units = selected(family, requested)?;
            // What the files no longer define is read from the unit files
            // themselves, which anyone may read.
            let stale = if whole {
                deploy::stale(family, &units)
            } else {
                Vec::new()
            };
            let built = build::first(options, shell, family, requested, build, false)?;
            let carried = build.carried(&built.stopped);
            Ok(((units, stale, built), carried))
        },
        |_, (units, stale, built), manager| {
            !stale.is_empty()
                || !built.stopped.is_empty()
                || deploy::any_running(manager, &built.rebuilt)
                || !deploy::settled(manager, units, options.all, !whole)
        },
        |session, family, (units, _, built)| {
            let (confirm, cap) = match wait {
                Some(seconds) => {
                    let wait = Duration::from_secs(u64::from(seconds));
                    (wait, Some(wait))
                }
                None => (family.own.file.apply.confirm(), None),
            };
            deploy::apply(session, family, &units, whole, confirm, cap, &built)
        },
    )
}

/// `uninstall`: the services stopped, disabled and removed. One that is not
/// installed, neither its unit file where rbm puts it nor anything the
/// manager knows, is said so; where none is, no password is asked for.
pub(super) fn uninstall(options: &Options, shell: &Shell, requested: &[String]) -> CliResult<()> {
    changing_when(
        options,
        shell,
        "uninstall",
        requested,
        |family| selected(family, requested).map(|units| (units, Vec::new())),
        |_, units, manager| {
            let kept = deploy::kept(units, options.all, !requested.is_empty());
            let taken: Vec<Unit> = units
                .iter()
                .filter(|unit| !kept.contains(&unit.unit))
                .cloned()
                .collect();
            !deploy::installed(manager, &deploy::directories(&taken), &taken).is_empty()
        },
        |session, family, units| {
            let own: usize = family
                .tree
                .first()
                .map_or(0, |workspace| workspace.services().len());
            // From the workspace that registers them, the submodules are asked
            // about: from inside one, it is the only one on the command line.
            // The services named are taken as they are.
            let units = if requested.is_empty() && family.tree.len() > 1 && units.len() > own {
                let (workspaces, services) = (family.tree.len() - 1, units.len() - own);
                session.shell.note(format!(
                    "this workspace registers {workspaces} submodule{}, with {services} service{}",
                    if workspaces == 1 { "" } else { "s" },
                    if services == 1 { "" } else { "s" }
                ));
                if session
                    .prompts
                    .yes_no("Uninstall their services as well?", true)?
                {
                    units
                } else {
                    units[..own].to_vec()
                }
            } else {
                units
            };
            deploy::uninstall(session, &units)
        },
    )
}

/// The units of the services named on the command line, each once and wherever
/// of the family they are declared: the file of one is trusted as the tree is,
/// as root runs what it says. Without a name, every service of the tree.
fn selected(family: &Family, requested: &[String]) -> CliResult<Vec<Unit>> {
    let mut selected: Vec<Unit> = Vec::new();
    for name in requested {
        let (workspace, service) = family.find(name)?;
        config::trusted(&workspace.path)?;
        let unit = workspace.resolve(service);
        if selected.iter().all(|chosen| chosen.unit != unit.unit) {
            selected.push(unit);
        }
    }
    if selected.is_empty() {
        return Ok(deploy::units(&family.tree));
    }
    Ok(selected)
}

/// `prune`: taking down the units whose `rbm.toml` is gone, the way `git
/// prune` forgets what nothing refers to any more.
pub(super) fn prune(options: &Options, shell: &Shell) -> CliResult<()> {
    // What needs no root comes first: a wrong file is told, and where there is
    // nothing to prune that is said, without a password being asked for.
    let (directories, flavour) = machine(options, shell)?;
    let orphaned = orphaned(&directories);
    if !orphaned.is_empty() {
        require_root(options, shell, "prune", flavour, Vec::new())?;
    }
    let session = session(
        shell,
        options,
        manager(shell, options, directories.clone(), flavour),
    );
    deploy::prune(&session, &directories, &orphaned)
}

/// The units whose `rbm.toml` is gone, each with the file it came from.
fn orphaned(directories: &[PathBuf]) -> Vec<(String, PathBuf)> {
    Registry::read(directories)
        .orphaned()
        .into_iter()
        .map(|managed| (managed.unit.clone(), managed.origin.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;
    use crate::cli::ros::config::Workspace;

    /// The unit files of what `selected` gives, in its order.
    fn files(units: &[Unit]) -> Vec<&str> {
        units.iter().map(|unit| unit.unit.as_str()).collect()
    }

    #[test]
    fn the_services_named_are_their_units_alone_wherever_they_are_declared() {
        let root = TempDir::new().unwrap();
        fs::create_dir_all(root.path().join("robot/perception")).unwrap();
        fs::write(
            root.path().join("robot/rbm.toml"),
            "submodules = [\"perception\"]\n[[services]]\nname = \"bringup\"\ncommand = \"a\"\n",
        )
        .unwrap();
        fs::write(
            root.path().join("robot/perception/rbm.toml"),
            "[[services]]\nname = \"vision.service\"\ncommand = \"b\"\n",
        )
        .unwrap();
        let family =
            Family::from(Workspace::open(&root.path().join("robot/perception/rbm.toml")).unwrap())
                .unwrap();

        // Without a name, every service of the tree: the workspace and what it
        // registers, not the file above.
        assert_eq!(
            vec!["vision.service"],
            files(&selected(&family, &[]).unwrap())
        );

        // Named, each once and as they were named; one of the file above too.
        let named = ["bringup", "vision", "vision.service"].map(String::from);
        assert_eq!(
            vec!["bringup.service", "vision.service"],
            files(&selected(&family, &named).unwrap())
        );

        // A name that is nobody's is refused before anything runs.
        let missing = selected(&family, &["vison".to_string()]).unwrap_err();
        assert!(
            missing.message().contains("no service 'vison'"),
            "{}",
            missing.message()
        );
    }
}
