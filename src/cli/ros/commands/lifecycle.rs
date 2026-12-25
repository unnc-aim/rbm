//! `rbm start`, `stop`, `restart`, `enable` and `disable`: the services named
//! on the command line, wherever of the family they are declared, or the
//! group the workspace defines without the ones its guards keep out.

use crate::cli::args::Options;
use crate::cli::error::CliResult;
use crate::cli::ros::config::Family;
use crate::cli::ros::deploy::systemd::Systemd;
use crate::cli::ros::deploy::{self, Guard};
use crate::cli::shell::Shell;

use super::{locate, require_root, session};

pub(super) fn start(options: &Options, shell: &Shell, requested: &[String]) -> CliResult<()> {
    group(
        options,
        shell,
        "start",
        "Starting",
        Guard::Start,
        requested,
        |systemd, units| systemd.start(units),
    )
}

pub(super) fn stop(options: &Options, shell: &Shell, requested: &[String]) -> CliResult<()> {
    group(
        options,
        shell,
        "stop",
        "Stopping",
        Guard::Stop,
        requested,
        |systemd, units| systemd.stop(units),
    )
}

pub(super) fn restart(options: &Options, shell: &Shell, requested: &[String]) -> CliResult<()> {
    group(
        options,
        shell,
        "restart",
        "Restarting",
        Guard::Restart,
        requested,
        |systemd, units| systemd.restart(units),
    )
}

pub(super) fn enable(options: &Options, shell: &Shell, requested: &[String]) -> CliResult<()> {
    group(
        options,
        shell,
        "enable",
        "Enabling",
        Guard::Start,
        requested,
        |systemd, units| systemd.enable(units),
    )
}

pub(super) fn disable(options: &Options, shell: &Shell, requested: &[String]) -> CliResult<()> {
    group(
        options,
        shell,
        "disable",
        "Disabling",
        Guard::Stop,
        requested,
        |systemd, units| {
            systemd.disable_now(units);
            Ok(())
        },
    )
}

/// `start`, `stop`, `restart`, `enable` and `disable`: the services named on
/// the command line, wherever of the family they are declared, or the group
/// the workspace defines without the ones its guards keep out.
#[allow(clippy::too_many_arguments)]
fn group(
    options: &Options,
    shell: &Shell,
    verb: &str,
    doing: &str,
    guard: Guard,
    requested: &[String],
    act: impl Fn(&Systemd, &[String]) -> CliResult<()>,
) -> CliResult<()> {
    // What needs no root comes first: a wrong file or a wrong name is told
    // without a password being asked for.
    let family = locate(options, shell)?;
    let units = if requested.is_empty() {
        deploy::units(&family.tree)
            .into_iter()
            .filter(|unit| deploy::in_group(unit, guard))
            .map(|unit| unit.unit)
            .collect()
    } else {
        named(&family, requested)?
    };

    if units.is_empty() {
        shell.note(format!("nothing to {verb}"));
        return Ok(());
    }
    require_root(options, shell, verb)?;
    shell.status(doing, deploy::join(&units));
    act(&session(shell, options).systemd, &units)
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
