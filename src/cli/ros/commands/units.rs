//! The commands that put the unit files of a workspace on the machine, bring
//! systemd in line with them, and take them down again: `install`, `apply`,
//! `update`, `uninstall` and `prune`. The first four act on the services named
//! on the command line, wherever of the family they are declared, or without
//! a name on every service.

use std::path::PathBuf;

use crate::cli::args::Options;
use crate::cli::error::CliResult;
use crate::cli::ros::config::{self, Family, Unit};
use crate::cli::ros::deploy::systemd::Systemd;
use crate::cli::ros::deploy::{self, registry::Registry};
use crate::cli::shell::Shell;

use super::{changing, changing_when, machine_directories, require_root, session};

/// `install`: the unit files written, nothing started. A unit file in place
/// as the file describes it is left as it is, and said to be unchanged; where
/// every one is, no password is asked for.
pub(super) fn install(options: &Options, shell: &Shell, requested: &[String]) -> CliResult<()> {
    changing_when(
        options,
        shell,
        "install",
        requested,
        |family| selected(family, requested),
        |_, units| deploy::anything_to_write(units),
        |session, _family, units| {
            let installed = deploy::install(session, &units)?;
            if session.systemd.is_dry_run() {
                return Ok(());
            }
            let count = installed.units.len();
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
            session.shell.status(
                "Finished",
                format!(
                    "{count} unit file{} in place{already}, none started yet; `rbm apply{names}` starts {}",
                    if count == 1 { "" } else { "s" },
                    if count == 1 { "it" } else { "them" }
                ),
            );
            Ok(())
        },
    )
}

/// `apply`: the unit files written, then every service brought up the way the
/// file says. One that is active, and enabled, so already is left alone; where
/// nothing is left to do, no password is asked for.
pub(super) fn apply(options: &Options, shell: &Shell, requested: &[String]) -> CliResult<()> {
    changing_when(
        options,
        shell,
        "apply",
        requested,
        |family| selected(family, requested),
        |_, units| {
            let systemd = Systemd::new(shell, options.verbose, options.dry_run);
            !deploy::settled(&systemd, units, options.all, !requested.is_empty())
        },
        |session, _family, units| deploy::apply(session, &units),
    )
}

/// `update`: what was deployed before is stopped, what the file no longer has
/// is removed, and the rest is applied. Of the services named, only they.
pub(super) fn update(options: &Options, shell: &Shell, requested: &[String]) -> CliResult<()> {
    changing(
        options,
        shell,
        "update",
        requested,
        |family| selected(family, requested),
        |session, family, units| deploy::update(session, family, &units, requested.is_empty()),
    )
}

/// `uninstall`: the services stopped, disabled and removed. One that is not
/// installed, neither its unit file where rbm puts it nor anything systemd
/// knows, is said so; where none is, no password is asked for.
pub(super) fn uninstall(options: &Options, shell: &Shell, requested: &[String]) -> CliResult<()> {
    changing_when(
        options,
        shell,
        "uninstall",
        requested,
        |family| selected(family, requested),
        |_, units| {
            let kept = deploy::kept(units, options.all, !requested.is_empty());
            let taken: Vec<Unit> = units
                .iter()
                .filter(|unit| !kept.contains(&unit.unit))
                .cloned()
                .collect();
            !deploy::installed(
                &Systemd::new(shell, options.verbose, options.dry_run),
                &deploy::directories(&taken),
                &taken,
            )
            .is_empty()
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
    let directories = machine_directories(options, shell)?;
    let orphaned = orphaned(&directories);
    if !orphaned.is_empty() {
        require_root(options, shell, "prune")?;
    }
    deploy::prune(&session(shell, options), &directories, &orphaned)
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
