//! `rbm status`: what the services are doing, in the layout of
//! `mmr instance list`. This workspace's group comes first, then the rest of
//! the family after a divider; `--machine` shows every unit of rbm's on this
//! machine, grouped by the file it came from. The columns are as wide as
//! their widest cell, and in a narrow terminal the right-hand ones are cut
//! short.

use std::path::{Path, PathBuf};

use crate::cli::args::Options;
use crate::cli::error::CliResult;
use crate::cli::ros::config::{Family, Unit};
use crate::cli::ros::deploy;
use crate::cli::ros::deploy::registry::Registry;
use crate::cli::ros::deploy::systemd::{Systemd, UnitState};
use crate::cli::shell::{ResultList, Shell, StatusStyle};

use super::{locate, machine_directories, pass_on, require_journal};

pub(super) fn run(
    options: &Options,
    shell: &Shell,
    requested: &[String],
    long: bool,
    machine: bool,
) -> CliResult<()> {
    let systemd = Systemd::new(shell, options.verbose, false);
    if machine {
        return machine_status(shell, options, &systemd, long);
    }
    let family = locate(options, shell)?;
    let groups = shown(&family, requested)?;
    let units: Vec<Unit> = groups
        .iter()
        .flat_map(|(units, _)| units.iter().cloned())
        .collect();
    if units.is_empty() {
        shell.result("No services found");
        return Ok(());
    }
    let names: Vec<String> = units.iter().map(|unit| unit.unit.clone()).collect();
    if long {
        // `systemctl status` exits non-zero for a unit that is not running;
        // that is passed on for scripts.
        require_journal(shell, "status --long")?;
        return pass_on(systemd.status(&names, 100)?);
    }
    let states = systemd.show(&names)?;
    render_status(shell, &groups, &states);
    Ok(())
}

/// The units to show: those named on the command line, or those of the
/// workspace's tree followed by those of the rest of the family.
fn shown(family: &Family, requested: &[String]) -> CliResult<Vec<(Vec<Unit>, Option<PathBuf>)>> {
    if !requested.is_empty() {
        let units = requested
            .iter()
            .map(|name| {
                family
                    .find(name)
                    .map(|(workspace, service)| workspace.resolve(service))
            })
            .collect::<CliResult<Vec<_>>>()?;
        return Ok(vec![(units, None)]);
    }
    let mut groups = vec![(deploy::units(&family.tree), None)];
    groups.extend(
        family
            .others
            .iter()
            .map(|workspace| (workspace.units(), Some(workspace.path.clone()))),
    );
    groups.retain(|(units, _)| !units.is_empty());
    Ok(groups)
}

/// What systemd says of a unit, and how to show it: its state, what became of
/// its unit file, and its description.
fn state_of<'a>(
    unit: &str,
    states: &'a [UnitState],
) -> (&'static str, StatusStyle, &'a str, &'a str) {
    let known = states
        .iter()
        .find(|state| state.id == unit)
        .filter(|state| state.load_state != "not-found");
    let Some(state) = known else {
        return (
            "MISSING",
            StatusStyle::Error,
            "not installed",
            "run `rbm apply`",
        );
    };
    // What became of the unit file, as against a unit that is not installed.
    let file = match state.unit_file_state.as_str() {
        "enabled" => "installed, enabled",
        "disabled" => "installed, disabled",
        "" => "-",
        other => other,
    };
    let (label, style) = match state.active_state.as_str() {
        "active" => ("ACTIVE", StatusStyle::Success),
        "failed" => ("FAILED", StatusStyle::Error),
        "activating" | "reloading" | "deactivating" => ("CHANGING", StatusStyle::Warning),
        _ => ("INACTIVE", StatusStyle::Muted),
    };
    (label, style, file, state.description.as_str())
}

/// The services with their state, in the layout of `mmr instance list`: this
/// workspace's group first, then the rest of the family after a divider.
fn render_status(shell: &Shell, groups: &[(Vec<Unit>, Option<PathBuf>)], states: &[UnitState]) {
    let count = |label: &str| {
        groups
            .iter()
            .flat_map(|(units, _)| units.iter())
            .filter(|unit| state_of(&unit.unit, states).0 == label)
            .count()
    };
    let (active, changing, failed) = (count("ACTIVE"), count("CHANGING"), count("FAILED"));
    let total: usize = groups.iter().map(|(units, _)| units.len()).sum();
    let color = shell.result_color();
    shell.result(format!(
        "Services: {}, Active: {}, Inactive: {}, Failed: {}",
        color.cyan_bold(&total.to_string()),
        color.green_bold(&active.to_string()),
        color.dim(&(total - active - failed - changing).to_string()),
        color.red_bold(&failed.to_string())
    ));
    shell.result_list_separator();
    let mut list = ResultList::new();
    for (units, from) in groups {
        // This workspace's own group comes first; each of the others under
        // the file it comes from.
        if let Some(from) = from {
            list.group(from.clone());
        }
        for unit in units {
            let (state, style, file, description) = state_of(&unit.unit, states);
            list.entry(state, &unit.unit, style, &[file, description]);
        }
    }
    shell.result_list(&list);
}

/// Every unit rbm manages on this machine, grouped by the file it came from.
fn machine_status(
    shell: &Shell,
    options: &Options,
    systemd: &Systemd,
    long: bool,
) -> CliResult<()> {
    let registry = Registry::read(&machine_directories(options, shell)?);
    if registry.all().is_empty() {
        shell.result("No services found");
        return Ok(());
    }
    let names: Vec<String> = registry
        .all()
        .iter()
        .map(|managed| managed.unit.clone())
        .collect();
    if long {
        require_journal(shell, "status --long")?;
        return pass_on(systemd.status(&names, 100)?);
    }
    let states = systemd.show(&names)?;
    let color = shell.result_color();
    let (active, failed) = (
        names
            .iter()
            .filter(|unit| state_of(unit, &states).0 == "ACTIVE")
            .count(),
        names
            .iter()
            .filter(|unit| state_of(unit, &states).0 == "FAILED")
            .count(),
    );
    shell.result(format!(
        "Services: {}, Active: {}, Inactive: {}, Failed: {}",
        color.cyan_bold(&names.len().to_string()),
        color.green_bold(&active.to_string()),
        color.dim(&(names.len() - active - failed).to_string()),
        color.red_bold(&failed.to_string())
    ));
    shell.result_list_separator();
    let mut list = ResultList::new();
    let mut origin: Option<&Path> = None;
    for managed in registry.all() {
        if origin != Some(managed.origin.as_path()) {
            list.group(managed.origin.clone());
            origin = Some(managed.origin.as_path());
        }
        let (state, style, file, description) = state_of(&managed.unit, &states);
        list.entry(state, &managed.unit, style, &[file, description]);
    }
    shell.result_list(&list);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::cli::ros::deploy;
    use crate::cli::ros::deploy::systemd::UnitState;
    use crate::cli::ros::deploy::tests::Fixture;
    use crate::cli::shell::DIVIDER;
    use crate::cli::test_support::captured_shell;

    use super::*;

    fn unit(id: &str, load: &str, active: &str, boot: &str, description: &str) -> UnitState {
        UnitState {
            id: id.to_string(),
            load_state: load.to_string(),
            active_state: active.to_string(),
            sub_state: "running".to_string(),
            unit_file_state: boot.to_string(),
            description: description.to_string(),
        }
    }

    #[test]
    fn status_shows_this_workspace_first_and_the_family_after_a_divider() {
        let fixture = Fixture::new("[[services]]\nname = \"talker\"\ncommand = \"a\"\n");
        let (shell, _human, result) = captured_shell();
        let family = fixture.family();
        let mut groups = vec![(deploy::units(&family.tree), None)];
        groups.push((
            vec![
                fixture
                    .units()
                    .into_iter()
                    .next()
                    .map(|mut unit| {
                        unit.unit = "vision.service".to_string();
                        unit
                    })
                    .unwrap(),
            ],
            Some(PathBuf::from("/home/ros/perception/rbm.toml")),
        ));
        let states = vec![
            unit("talker.service", "loaded", "active", "enabled", "Talker"),
            unit("vision.service", "loaded", "failed", "disabled", "Vision"),
        ];

        render_status(&shell, &groups, &states);

        assert_eq!(
            format!(
                "Services: 2, Active: 1, Inactive: 0, Failed: 1\n========================================================\n  [00] [ACTIVE] <talker.service> installed, enabled   Talker\n{DIVIDER}\nfrom /home/ros/perception/rbm.toml\n  [01] [FAILED] <vision.service> installed, disabled  Vision\n",
            ),
            result.text()
        );
    }

    #[test]
    fn the_columns_are_as_wide_as_their_widest_cell_and_a_missing_unit_says_what_to_do() {
        let fixture = Fixture::new(concat!(
            "[[services]]\nname = \"talker\"\ncommand = \"a\"\n\n",
            "[[services]]\nname = \"infantry-chassis\"\ncommand = \"b\"\n\n",
            "[[services]]\nname = \"listener\"\ncommand = \"c\"\n",
        ));
        let (shell, _human, result) = captured_shell();
        let family = fixture.family();
        let groups = vec![(deploy::units(&family.tree), None)];
        // systemd has nothing to say of listener.service.
        let states = vec![
            unit(
                "talker.service",
                "loaded",
                "active",
                "enabled",
                "ROS 2 demo: publishes Hello World",
            ),
            unit(
                "infantry-chassis.service",
                "loaded",
                "inactive",
                "disabled",
                "ROS2 Infantry Chassis Controller",
            ),
        ];

        render_status(&shell, &groups, &states);

        assert_eq!(
            concat!(
                "Services: 3, Active: 1, Inactive: 2, Failed: 0\n",
                "========================================================\n",
                "  [00] [ACTIVE]   <talker.service>           installed, enabled   ROS 2 demo: publishes Hello World\n",
                "  [01] [INACTIVE] <infantry-chassis.service> installed, disabled  ROS2 Infantry Chassis Controller\n",
                "  [02] [MISSING]  <listener.service>         not installed        run `rbm apply`\n",
            ),
            result.text()
        );
    }
}
