//! `rbm start`, `stop`, `restart`, `enable` and `disable`: the services named
//! on the command line, wherever of the family they are declared, or the
//! group the workspace defines without the ones its guards keep out. A service
//! that is as asked already is left alone and said; where every one is,
//! nothing runs and no password is asked for. `start` and `restart` build what
//! the services run first with `--build`, and `start` brings up again what it
//! built and finds running already, as what it runs is new. What the build
//! stopped is started again: for `restart` its own services, stopped before
//! the build without asking, started after it.

use crate::cli::args::{Build, Options};
use crate::cli::error::CliResult;
use crate::cli::ros::config::Family;
use crate::cli::ros::deploy::{self, Guard, Manager, UnitState};
use crate::cli::shell::Shell;

use super::{build, locate, manager, require_root, session};

/// `start`: with `--build`, what the services run is built first, as `rbm
/// build` does.
pub(super) fn start(
    options: &Options,
    shell: &Shell,
    requested: &[String],
    build: &Build,
) -> CliResult<()> {
    group(
        options,
        shell,
        Kind {
            verb: "start",
            doing: "Starting",
            guard: Guard::Start,
            settled: active,
            already: "running already",
        },
        requested,
        build,
        |manager, units| manager.start(units),
    )
}

pub(super) fn stop(options: &Options, shell: &Shell, requested: &[String]) -> CliResult<()> {
    group(
        options,
        shell,
        Kind {
            verb: "stop",
            doing: "Stopping",
            guard: Guard::Stop,
            settled: inactive,
            already: "stopped already",
        },
        requested,
        &Build::default(),
        |manager, units| manager.stop(units),
    )
}

/// `restart`: with `--build`, what the services run is built first, as `rbm
/// build` does.
pub(super) fn restart(
    options: &Options,
    shell: &Shell,
    requested: &[String],
    build: &Build,
) -> CliResult<()> {
    group(
        options,
        shell,
        Kind {
            verb: "restart",
            doing: "Restarting",
            guard: Guard::Restart,
            // A restart is never done already.
            settled: never,
            already: "",
        },
        requested,
        build,
        |manager, units| manager.restart(units),
    )
}

pub(super) fn enable(options: &Options, shell: &Shell, requested: &[String]) -> CliResult<()> {
    group(
        options,
        shell,
        Kind {
            verb: "enable",
            doing: "Enabling",
            guard: Guard::Start,
            settled: enabled,
            already: "enabled already",
        },
        requested,
        &Build::default(),
        |manager, units| manager.enable(units),
    )
}

pub(super) fn disable(options: &Options, shell: &Shell, requested: &[String]) -> CliResult<()> {
    group(
        options,
        shell,
        Kind {
            verb: "disable",
            doing: "Disabling",
            guard: Guard::Stop,
            settled: disabled,
            already: "disabled already",
        },
        requested,
        &Build::default(),
        |manager, units| {
            manager.disable_now(units);
            Ok(())
        },
    )
}

/// What the five commands share: how each is named and what it says it is
/// doing, the group it acts on without names, and the state a service is in
/// when it is as asked already.
struct Kind {
    verb: &'static str,
    doing: &'static str,
    guard: Guard,
    /// Whether the manager has a service as this command wants it.
    settled: fn(&UnitState) -> bool,
    /// How a service that is so already is said to be.
    already: &'static str,
}

fn active(state: &UnitState) -> bool {
    state.active_state == "active"
}

fn inactive(state: &UnitState) -> bool {
    state.active_state == "inactive"
}

fn enabled(state: &UnitState) -> bool {
    state.unit_file_state == "enabled"
}

/// `disable` stops a service too, so one that still runs is not as asked.
fn disabled(state: &UnitState) -> bool {
    state.active_state == "inactive" && state.unit_file_state != "enabled"
}

fn never(_: &UnitState) -> bool {
    false
}

/// `start`, `stop`, `restart`, `enable` and `disable`: the services named on
/// the command line, wherever of the family they are declared, or the group
/// the workspace defines without the ones its guards keep out. With `--build`,
/// what the services run is built first as this user; what it built and is as
/// asked already is brought up again, as what it runs is new, and what it
/// stopped is started again.
fn group(
    options: &Options,
    shell: &Shell,
    kind: Kind,
    requested: &[String],
    build: &Build,
    act: impl Fn(&dyn Manager, &[String]) -> CliResult<()>,
) -> CliResult<()> {
    // What needs no root comes first: a wrong file or a wrong name is told
    // without a password being asked for.
    let family = locate(options, shell)?;
    let flavour = family.flavour()?;
    let units = chosen(&family, kind.guard, requested)?;
    if units.is_empty() {
        shell.note(format!("nothing to {}", kind.verb));
        return Ok(());
    }

    // The build comes before the password too, as a build as root would make
    // root the owner of what it builds; the run as root is given `--built`
    // and what the build stopped.
    let built = build::first(
        options,
        shell,
        &family,
        requested,
        build,
        kind.verb == "restart",
    )?;

    // A service that is as asked already is left alone, and said; where every
    // one is, nothing runs and no password is asked for. What was built and
    // runs is not as asked, as it still runs what it ran before: it is
    // brought up again. What the build stopped outside these services has
    // this command to start it again, and nobody else.
    let session = session(
        shell,
        options,
        manager(shell, options, family.unit_dirs(), flavour),
    );
    let (todo, done) = session.manager.split(&units, kind.settled);
    let (again, done): (Vec<String>, Vec<String>) = done
        .into_iter()
        .partition(|unit| built.rebuilt.contains(unit));
    let returned: Vec<String> = built
        .stopped
        .iter()
        .filter(|unit| !units.contains(unit))
        .cloned()
        .collect();
    if todo.is_empty() && again.is_empty() && returned.is_empty() {
        shell.note(format!(
            "nothing to {}: {} {} {}",
            kind.verb,
            deploy::join(&done),
            deploy::is_are(&done),
            kind.already
        ));
        return Ok(());
    }
    require_root(
        options,
        shell,
        kind.verb,
        flavour,
        build.carried(&built.stopped),
    )?;
    if !todo.is_empty() {
        shell.status(kind.doing, deploy::join(&todo));
        act(session.manager.as_ref(), &todo)?;
    }
    if !again.is_empty() {
        shell.status(
            "Restarting",
            format!(
                "{}: {}",
                deploy::join(&again),
                deploy::what_was_built(&again)
            ),
        );
        session.manager.restart(&again)?;
    }
    if !returned.is_empty() {
        shell.status(
            "Starting",
            format!("{}: stopped for the build", deploy::join(&returned)),
        );
        session.manager.start(&returned)?;
    }
    if !done.is_empty() {
        shell.note(format!(
            "{} {} {}",
            deploy::join(&done),
            deploy::is_are(&done),
            kind.already
        ));
    }
    Ok(())
}

/// The units a command of the group acts on: the services named on the
/// command line, each once, or without a name the group `guard` keeps nothing
/// out of.
pub(super) fn chosen(
    family: &Family,
    guard: Guard,
    requested: &[String],
) -> CliResult<Vec<String>> {
    if requested.is_empty() {
        Ok(deploy::units(&family.tree)
            .into_iter()
            .filter(|unit| deploy::in_group(unit, guard))
            .map(|unit| unit.unit)
            .collect())
    } else {
        named(family, requested)
    }
}

/// The unit files of the services named on the command line, each once.
pub(super) fn named(family: &Family, requested: &[String]) -> CliResult<Vec<String>> {
    let mut selected = Vec::new();
    for name in requested {
        let (workspace, service) = family.find(name)?;
        let unit = workspace.resolve(service).unit;
        if !selected.contains(&unit) {
            selected.push(unit);
        }
    }
    Ok(selected)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;
    use crate::cli::ros::config::Workspace;

    /// What the manager says of one unit.
    fn state(active: &str, enabled: &str) -> UnitState {
        UnitState {
            id: "a.service".into(),
            load_state: "loaded".into(),
            active_state: active.into(),
            sub_state: "dead".into(),
            unit_file_state: enabled.into(),
            description: String::new(),
            restarts: None,
            active_for: None,
            result: None,
            exit: None,
        }
    }

    #[test]
    fn a_service_is_as_asked_already_only_where_nothing_is_left_to_do() {
        // Still on its way up: `start` waits for it.
        assert!(active(&state("active", "disabled")));
        assert!(!active(&state("activating", "enabled")));

        // Failed is not stopped: `stop` clears it.
        assert!(inactive(&state("inactive", "enabled")));
        assert!(!inactive(&state("failed", "enabled")));

        assert!(enabled(&state("inactive", "enabled")));
        assert!(!enabled(&state("active", "disabled")));

        // `disable` stops a service too, and a unit systemd does not know
        // has nothing to disable.
        assert!(disabled(&state("inactive", "disabled")));
        assert!(disabled(&state("inactive", "")));
        assert!(!disabled(&state("active", "disabled")));
        assert!(!disabled(&state("inactive", "enabled")));

        // A restart is never done already.
        assert!(!never(&state("active", "enabled")));
    }

    #[test]
    fn a_service_is_found_by_its_name_or_suffix_wherever_of_the_family_it_is() {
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

        // Naming the same service twice acts on it once, and a service of the
        // workspace above can be named from below.
        assert_eq!(
            vec!["vision.service", "bringup.service"],
            named(
                &family,
                &[
                    "vision".to_string(),
                    "vision.service".to_string(),
                    "bringup".to_string()
                ]
            )
            .unwrap()
        );
        let missing = named(&family, &["vison".to_string()]).unwrap_err();
        assert!(
            missing.message().contains("no service 'vison'"),
            "{}",
            missing.message()
        );
        assert!(
            missing
                .help_text()
                .unwrap()
                .contains("did you mean `vision`?"),
            "{:?}",
            missing.help_text()
        );
    }
}
