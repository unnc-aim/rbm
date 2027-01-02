//! Deploying workspaces: writing the unit files, starting them, bringing
//! the service manager in line with the files, and taking everything down
//! again.
//!
//! Two settings on a service keep it out of the commands that take no names:
//! `start = "manual"` ("start this only on demand") and `stop = "manual"`
//! ("keep this running"). Both give way to `--all`, and to the service being
//! named on the command line.
//!
//! A command that finds its work done says so: a unit file in place as its
//! service describes it is left as it is, a service that is active, or enabled,
//! as asked is not started again, and a service that is installed nowhere, and
//! that the service manager knows nothing of, is not uninstalled.
//!
//! [`self::unit`] turns a service into a unit file for systemd and
//! [`self::plist`] into one for launchd, and both read back what rbm wrote
//! into one; [`registry`] says which files on the machine are rbm's, and
//! [`self::systemd`] and [`self::launchd`] spell out the calls to `systemctl`
//! and to `launchctl`, over what the two share in [`manager`].

pub(super) mod launchd;
mod manager;
mod marker;
pub(super) mod plist;
pub(super) mod registry;
pub(super) mod systemd;
pub(super) mod unit;

pub(crate) use manager::command_line;
pub(super) use manager::{Exit, Manager, UnitState};

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::config::{Family, Flavour, Health, Policy, Unit, Workspace, stem};
use crate::cli::ros::health;
use crate::cli::ros::terminal::diff::unified;
use crate::cli::ros::terminal::prompt::Prompts;
use crate::cli::shell::Shell;

use registry::Registry;

/// Everything the operations need around them.
pub struct Session<'a> {
    pub shell: &'a Shell,
    /// The service manager of the machine: systemd, or launchd on macOS.
    pub manager: Box<dyn Manager + 'a>,
    pub prompts: Prompts<'a>,
    /// Include the services kept out of the group by `start` or `stop`.
    pub include_manual: bool,
    /// The services were named on the command line, as `start` and `stop`
    /// name theirs: what `start = "manual"` and `stop = "manual"` keep out of
    /// a group does not keep a named service from being started or taken
    /// down. A kept-running service is still asked about when its unit
    /// changes.
    pub chosen: bool,
    /// Where what was counted of the health checks is kept between commands;
    /// `None` is where every command keeps it, under the cache of the user.
    pub cache: Option<PathBuf>,
}

/// What came out of writing the unit files.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Installed {
    /// Every service whose unit file is in place, started or not.
    pub units: Vec<String>,
    /// In place as the file describes them already: nothing was written.
    pub unchanged: Vec<String>,
    /// Left alone by `apply`, being active, and enabled where the file says
    /// so, already.
    pub settled: Vec<String>,
    /// To enable for boot and start now.
    pub enable_now: Vec<String>,
    /// To start only: `enable = false`.
    pub start_only: Vec<String>,
    /// To restart: running a unit file that this run wrote again, kept
    /// running by `stop = "manual"` or not.
    pub restart: Vec<String>,
    /// To enable for boot only: unchanged, and kept running.
    pub enable_only: Vec<String>,
    /// Installed but not started: `start = "manual"`.
    pub deferred_start: Vec<String>,
    /// Not installed: a source script is missing, or a file was in the way.
    pub skipped: Vec<String>,
    /// Written by this install: put in place, or brought up to date.
    pub written: Vec<String>,
    /// Stopped for the build just before, and in place: to be started again,
    /// as each ran before it.
    pub stopped: Vec<String>,
}

/// What `--build` came to just before a command's own work.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Built {
    /// The services whose package was built: one that still runs is brought
    /// up again, as what it runs is new.
    pub rebuilt: Vec<String>,
    /// The services stopped for the build: each is started again, as it ran
    /// before it.
    pub stopped: Vec<String>,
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

/// `is` or `are`, as one unit or many reads.
pub fn is_are(units: &[String]) -> &'static str {
    if units.len() == 1 { "is" } else { "are" }
}

/// Why what `--build` built is brought up again, as one unit or many reads:
/// `what it runs was built`.
pub fn what_was_built(units: &[String]) -> String {
    let (who, verb) = if units.len() == 1 {
        ("it", "runs")
    } else {
        ("they", "run")
    };
    format!("what {who} {verb} was built")
}

/// The services that `uninstall` keeps running: those with
/// `stop = "manual"`, unless `--all` was given or they are among the named.
pub fn kept(units: &[Unit], include_manual: bool, chosen: bool) -> Vec<String> {
    units
        .iter()
        .filter(|unit| unit.stop == Policy::Manual && !include_manual && !chosen)
        .map(|unit| unit.unit.clone())
        .collect()
}

/// Whether the unit file of `unit` holds what `rbm.toml` describes now.
pub fn unchanged(unit: &Unit) -> bool {
    holds(&unit_file(unit), &render(unit))
}

/// The file of a unit as rbm writes it: a unit file for systemd, a plist
/// for launchd.
fn render(unit: &Unit) -> String {
    match unit.flavour {
        Flavour::Systemd => unit::render(unit),
        Flavour::Launchd => plist::render(unit),
    }
}

/// What the file of a unit says of itself, by the manager it is for.
fn inspect(text: &str, flavour: Flavour) -> marker::OnDisk {
    match flavour {
        Flavour::Systemd => unit::inspect(text),
        Flavour::Launchd => plist::inspect(text),
    }
}

/// Whether the file at `path` runs the service as `unit` describes, so that
/// one kept running need not be stopped for it to be written over: systemd
/// reads the same unit where only the lines of rbm differ, and a plist, of
/// one layout only, has to be as rbm writes it.
fn reads_the_same(path: &Path, unit: &Unit) -> bool {
    match unit.flavour {
        Flavour::Systemd => unit::reads_the_same(path, unit),
        Flavour::Launchd => holds(path, &plist::render(unit)),
    }
}

/// Whether the unit file at `path` is in place with exactly this `content`.
fn holds(path: &Path, content: &str) -> bool {
    std::fs::read_to_string(path).is_ok_and(|deployed| deployed == content)
}

/// Whether writing the unit files would write anything. Asked before root is,
/// so that an `install` which finds every file in place asks for no password.
pub fn anything_to_write(units: &[Unit]) -> bool {
    units.iter().any(|unit| !unchanged(unit))
}

/// Whether `apply` would find every service as the files want it, so that
/// nothing is left for root: nothing to write, and each service that would be
/// started or enabled active, and enabled, already. A service kept running is
/// put on the boot by `apply` alone, so the file's wanting that is work until
/// the manager made it so. Asked before root is, as [`anything_to_write`] is.
pub fn settled(manager: &dyn Manager, units: &[Unit], include_manual: bool, chosen: bool) -> bool {
    if anything_to_write(units) {
        return false;
    }
    let names = units
        .iter()
        .map(|unit| unit.unit.clone())
        .collect::<Vec<_>>();
    let Some(known) = manager.known(&names) else {
        return false;
    };
    let state_of = |unit: &Unit| known.iter().find(|state| state.id == unit.unit);
    units.iter().all(|unit| {
        if unit.stop == Policy::Manual && !include_manual && unit.enable {
            let enabled = state_of(unit).is_some_and(|state| state.unit_file_state == "enabled");
            if !enabled {
                return false;
            }
        }
        // A service that starts only on demand is left as it is.
        if !(include_manual || chosen || unit.start == Policy::Auto) {
            return true;
        }
        state_of(unit).is_some_and(|state| {
            state.active_state == "active" && (!unit.enable || state.unit_file_state == "enabled")
        })
    })
}

/// Whether any of `units` is active, as the manager knows. Asked before root
/// is, for what `rbm apply --build` restarts.
pub fn any_running(manager: &dyn Manager, units: &[String]) -> bool {
    !units.is_empty()
        && manager.known(units).is_some_and(|known| {
            known
                .iter()
                .any(|state| units.contains(&state.id) && state.active_state == "active")
        })
}

/// The units of `units` that are installed on the machine: those with a unit
/// file in one of `directories`, and of the rest those the manager knows from
/// wherever, as a service whose file was moved or deleted by hand still runs.
/// Asked before root is, as [`anything_to_write`] is, so that an `uninstall`
/// with none asks for no password.
pub fn installed(manager: &dyn Manager, directories: &[PathBuf], units: &[Unit]) -> Vec<String> {
    let (found, missing): (Vec<&Unit>, Vec<&Unit>) = units
        .iter()
        .partition(|unit| unit_file_of(directories, &unit.unit, unit.flavour).is_some());
    let names = missing
        .iter()
        .map(|unit| unit.unit.clone())
        .collect::<Vec<_>>();
    let known = manager.known(&names).unwrap_or_default();
    found
        .iter()
        .map(|unit| unit.unit.clone())
        .chain(
            missing
                .iter()
                .filter(|unit| {
                    known
                        .iter()
                        .any(|state| state.id == unit.unit && state.load_state != "not-found")
                })
                .map(|unit| unit.unit.clone()),
        )
        .collect()
}

/// Write the unit files; nothing is started, and nothing is enabled for
/// boot: that is for `apply`, and for the manager, which has every file read
/// again. `stopped` are the services the build just before stopped: one that
/// is kept running has no run to keep, so its file is written as any other's,
/// and one that starts only on demand is said among those to start again.
pub fn install(session: &Session, units: &[Unit], stopped: &[String]) -> CliResult<Installed> {
    let mut installed = Installed::default();
    let mut written: Vec<String> = Vec::new();
    for unit in units {
        let missing: Vec<PathBuf> = unit
            .source_scripts
            .iter()
            .filter(|script| !script.is_file())
            .cloned()
            .collect();
        if !missing.is_empty() {
            for script in &missing {
                session
                    .shell
                    .warning(format!("source script not found: {}", script.display()));
            }
            session.shell.warning(format!(
                "skipping {}: if it runs a package installed with ROS, give the service its own `source_scripts`; if it needs this workspace, build the workspace first",
                unit.unit
            ));
            installed.skipped.push(unit.unit.clone());
            continue;
        }

        let unit_file = unit_file(unit);
        let content = render(unit);
        let in_place = holds(&unit_file, &content);

        // A service that is kept running is left alone unless its unit file
        // would change; then it takes a stop to put the change in place. A
        // change in the lines of rbm alone is written over it, as the
        // manager runs the same service from the file as before. One the
        // build stopped is down already, and written as any other.
        let mut changed = false;
        if unit.stop == Policy::Manual
            && !session.include_manual
            && unit_file.is_file()
            && !stopped.contains(&unit.unit)
        {
            let as_read = !in_place && reads_the_same(&unit_file, unit);
            if in_place || as_read {
                if as_read {
                    write_unit(session, &unit_file, &content, unit)?;
                    written.push(unit.unit.clone());
                }
                session.shell.status(
                    "Unchanged",
                    format!("{} (stop = \"manual\"), left running", unit.unit),
                );
                installed.units.push(unit.unit.clone());
                installed.unchanged.push(unit.unit.clone());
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

        if in_place {
            // In place as the file describes it, from an install before: left
            // as it is, and nothing for systemd to reload.
            session.shell.status("Unchanged", &unit.unit);
            installed.unchanged.push(unit.unit.clone());
        } else {
            if !confirm_replacement(session, &unit_file, unit, &content)? {
                installed.skipped.push(unit.unit.clone());
                continue;
            }
            write_unit(session, &unit_file, &content, unit)?;
            written.push(unit.unit.clone());
        }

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

    if !written.is_empty() {
        session.manager.reload()?;
    }
    installed.written = written;
    installed.stopped = stopped
        .iter()
        .filter(|unit| installed.units.contains(unit))
        .cloned()
        .collect();
    // What the build stopped is started again, so it is not left to whoever.
    let deferred: Vec<String> = installed
        .deferred_start
        .iter()
        .filter(|unit| !installed.stopped.contains(unit))
        .cloned()
        .collect();
    if !deferred.is_empty() {
        session.shell.note(format!(
            "installed but not started (start = \"manual\"): {}",
            join(&deferred)
        ));
    }
    if !installed.skipped.is_empty() {
        session
            .shell
            .warning(format!("not installed: {}", join(&installed.skipped)));
    }
    Ok(installed)
}

/// The units these files deployed before and no longer define.
pub fn stale(family: &Family, units: &[Unit]) -> Vec<String> {
    let registry = Registry::read(&family.unit_dirs());
    family
        .tree
        .iter()
        .flat_map(|workspace| registry.from(&workspace.key()))
        .filter(|previous| !units.iter().any(|unit| unit.unit == **previous))
        .collect()
}

/// Bring the machine in line with the files. What they no longer define is
/// taken down first; then the unit files are written, and every service is
/// brought up the way its file describes it. A service that is up as its file
/// wants it already is left alone, and one that runs a unit file written again
/// is restarted, so that it runs what the file says now. A service whose unit
/// file is missing a source script is left as it is, running or not. What
/// this run brought up is waited for `confirm`, and a service that is not
/// active then is said, and fails `apply`; one with health checks is waited
/// for until it is healthy, `cap` at most, and one that is not then fails
/// `apply` too. A service starts once those it requires are up, and healthy.
/// `built` is what `--build` came to just before: a service whose package was
/// built and still runs is restarted, as what it runs is new, and one the
/// build stopped is started again, as it ran before it.
pub fn apply(
    session: &Session,
    family: &Family,
    units: &[Unit],
    whole: bool,
    confirm: Duration,
    cap: Option<Duration>,
    built: &Built,
) -> CliResult<()> {
    if whole {
        let stale = stale(family, units);
        if stale.is_empty() {
            session
                .shell
                .verbose_status("Checked", "no unit of these files is gone from them");
        } else {
            remove(
                session,
                &family.unit_dirs(),
                &stale,
                "no longer in the config",
            )?;
        }
    }

    let mut installed = install(session, units, &built.stopped)?;
    // On a dry run the planned commands say everything there is to say.
    let live = !session.manager.is_dry_run();

    // A service that starts only on demand is kept from the next boot: under
    // launchd a file in place would come there by itself.
    session.manager.park(&installed.deferred_start)?;

    // A service that is active, and enabled where the file says so, already
    // is left alone; one that runs a file written again, or what was built
    // just before, is restarted.
    settle(session.manager.as_ref(), &mut installed, &built.rebuilt);

    // What the build stopped and nothing else here starts is started again:
    // a service that starts only on demand, and one stopped outside the
    // services applied.
    let back: Vec<String> =
        installed
            .stopped
            .iter()
            .filter(|unit| {
                !installed.enable_now.contains(unit)
                    && !installed.start_only.contains(unit)
                    && !installed.restart.contains(unit)
            })
            .chain(built.stopped.iter().filter(|unit| {
                !installed.stopped.contains(unit) && !installed.skipped.contains(unit)
            }))
            .cloned()
            .collect();

    // What a service needs up first goes before it, in groups: each group is
    // brought up and waited for before the next starts, so that a service
    // finds what it requires up, and healthy where it has checks. Under
    // launchd that is by hand as it were, one service after another.
    let restarted = |unit: &String| installed.restart.contains(unit);
    let started: Vec<String> = installed
        .enable_now
        .iter()
        .chain(&installed.start_only)
        .filter(|unit| !restarted(unit))
        .cloned()
        .collect();
    let brought_up: Vec<String> = started.iter().chain(&installed.restart).cloned().collect();
    // What this run brought up is waited for; only those that stayed up are
    // counted as started or restarted, and only those with checks healthy.
    let mut stayed = Stayed::default();
    let mut unhealthy = Vec::new();
    let mut first = true;
    for group in groups(units, &brought_up) {
        let of = |of: &[String]| {
            group
                .iter()
                .filter(|unit| of.contains(unit))
                .cloned()
                .collect::<Vec<_>>()
        };
        let (now, on_demand, again) = (
            of(&installed.enable_now),
            of(&installed.start_only),
            of(&installed.restart),
        );
        if !now.is_empty() {
            if live {
                session.shell.status(
                    "Enabling",
                    format!("{} for boot, and starting {}", join(&now), them(&now)),
                );
            }
            session.manager.enable_now(&now)?;
        }
        // Kept running, so never brought up: enabled with the first group,
        // or with none.
        if first && !installed.enable_only.is_empty() {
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
            session.manager.enable(&installed.enable_only)?;
        }
        if !on_demand.is_empty() {
            if live {
                session.shell.status(
                    "Starting",
                    format!(
                        "{} without enabling {} on boot",
                        join(&on_demand),
                        them(&on_demand)
                    ),
                );
            }
            session.manager.start_only(&on_demand)?;
        }
        if !again.is_empty() {
            if live {
                // Why each is restarted: its unit file was written again, or
                // what it runs was built.
                let changed: Vec<String> = again
                    .iter()
                    .filter(|unit| !built.rebuilt.contains(unit))
                    .cloned()
                    .collect();
                let rebuilt: Vec<String> = again
                    .iter()
                    .filter(|unit| built.rebuilt.contains(unit))
                    .cloned()
                    .collect();
                if !changed.is_empty() {
                    session.shell.status(
                        "Restarting",
                        format!("{}: {} unit file changed", join(&changed), their(&changed)),
                    );
                }
                if !rebuilt.is_empty() {
                    session.shell.status(
                        "Restarting",
                        format!("{}: {}", join(&rebuilt), what_was_built(&rebuilt)),
                    );
                }
            }
            session.manager.restart(&again)?;
        }
        first = false;
        if !live {
            continue;
        }
        let up_at = Instant::now();
        let group_started: Vec<String> = started
            .iter()
            .filter(|unit| group.contains(unit))
            .cloned()
            .collect();
        let group_restarted: Vec<String> = installed
            .restart
            .iter()
            .filter(|unit| group.contains(unit))
            .cloned()
            .collect();
        let group_stayed = stayed_up(session, &group_started, &group_restarted, confirm)?;
        stayed.started += group_stayed.started;
        stayed.restarted += group_stayed.restarted;
        stayed.down.extend(group_stayed.down);
        // Those with checks are waited for until they are healthy.
        let with_checks: Vec<&Unit> = units
            .iter()
            .filter(|unit| unit.health.is_some() && group.contains(&unit.unit))
            .filter(|unit| !stayed.down.iter().any(|(down, _)| down == &unit.unit))
            .collect();
        unhealthy.extend(waited_healthy(session, &with_checks, cap, up_at)?);
    }
    // What the build stopped, once everything it may need is up.
    if !back.is_empty() {
        if live {
            session.shell.status(
                "Starting",
                format!("{}: stopped for the build", join(&back)),
            );
        }
        session.manager.start(&back)?;
        if live {
            let back_stayed = stayed_up(session, &back, &[], confirm)?;
            stayed.started += back_stayed.started;
            stayed.down.extend(back_stayed.down);
        }
    }
    if !live {
        session
            .shell
            .status("Finished", "dry run: nothing was changed");
        return Ok(());
    }
    let down = (started.len() + back.len() + installed.restart.len())
        .saturating_sub(stayed.started + stayed.restarted);
    let on_demand = installed
        .deferred_start
        .iter()
        .filter(|unit| !restarted(unit) && !back.contains(unit))
        .count();
    let kept = installed.units.len().saturating_sub(
        started.len() + back.len() + installed.restart.len() + on_demand + installed.settled.len(),
    );
    let mut count = format!("{} started", stayed.started);
    if stayed.restarted > 0 {
        count += &format!(", {} restarted", stayed.restarted);
    }
    if !installed.settled.is_empty() {
        count += &format!(", {} running already", installed.settled.len());
    }
    if down > 0 {
        count += &format!(", {down} did not stay up");
    }
    if !unhealthy.is_empty() {
        count += &format!(", {} did not become healthy", unhealthy.len());
    }
    count += &format!(", {on_demand} installed on demand, {kept} kept running");
    session.shell.status("Finished", count);
    if !installed.start_only.is_empty() {
        session.shell.note(format!(
            "{} will not start on boot (enable = false)",
            join(&installed.start_only)
        ));
    }
    failed(&stayed.down, &unhealthy)
}

/// The error of `apply` where some service did not stay up or become healthy,
/// naming their logs; `Ok` where all did.
fn failed(down: &[(String, String)], unhealthy: &[(String, String)]) -> CliResult<()> {
    if down.is_empty() && unhealthy.is_empty() {
        return Ok(());
    }
    let mut said = Vec::new();
    for (what, units) in [
        ("did not stay up", down),
        ("did not become healthy", unhealthy),
    ] {
        if !units.is_empty() {
            said.push(format!(
                "{} service{} {what}",
                units.len(),
                if units.len() == 1 { "" } else { "s" }
            ));
        }
    }
    let logs: Vec<String> = down
        .iter()
        .chain(unhealthy)
        .map(|(unit, _)| format!("`rbm logs {}`", stem(unit)))
        .collect();
    Err(CliError::with_help(
        said.join(", "),
        format!(
            "see what {} wrote with {}",
            if logs.len() == 1 { "it" } else { "they" },
            logs.join(" and ")
        ),
    ))
}

/// The services `brought_up` in groups, in the order of [`in_order`]: the
/// group being made ends at a service that requires one of it, so that the
/// next group, and that service with it, waits for the first to be up. A
/// service that requires nothing of the group joins it. One empty group where
/// nothing is brought up, for what is only enabled.
fn groups(units: &[Unit], brought_up: &[String]) -> Vec<Vec<String>> {
    let requires = |unit: &str| {
        units
            .iter()
            .find(|candidate| candidate.unit == unit)
            .map(|unit| &unit.requires)
            .into_iter()
            .flatten()
            // What a unit requires is named as its manager knows it.
            .filter_map(|name| {
                units
                    .iter()
                    .find(|candidate| candidate.flavour.identity(&candidate.unit) == *name)
                    .map(|unit| unit.unit.clone())
            })
            .collect::<Vec<_>>()
    };
    let mut groups: Vec<Vec<String>> = vec![Vec::new()];
    for unit in in_order(units, brought_up) {
        if requires(&unit)
            .iter()
            .any(|need| groups.last().is_some_and(|group| group.contains(need)))
        {
            groups.push(Vec::new());
        }
        groups
            .last_mut()
            .expect("a group is always being made")
            .push(unit);
    }
    groups
}

/// What came of waiting for the services this run brought up.
#[derive(Debug, Default)]
struct Stayed {
    /// How many of the started are up, as the `Finished` line counts them.
    started: usize,
    /// How many of the restarted are up.
    restarted: usize,
    /// Those that did not stay up, with what became of them.
    down: Vec<(String, String)>,
}

/// Wait `confirm` after the services this run brought up were started, and
/// ask the manager once whether they stayed: a unit that is active, and not
/// on its way to being started again, did. Any other is said with a warning
/// and how it ended, and fails `apply` at the end. Nothing is asked where
/// nothing was brought up, or where the wait is nothing.
fn stayed_up(
    session: &Session,
    started: &[String],
    restarted: &[String],
    confirm: Duration,
) -> CliResult<Stayed> {
    let brought_up: Vec<String> = started.iter().chain(restarted).cloned().collect();
    if brought_up.is_empty() || confirm.is_zero() {
        return Ok(Stayed {
            started: started.len(),
            restarted: restarted.len(),
            down: Vec::new(),
        });
    }
    session.shell.status(
        "Confirming",
        format!(
            "{} service{} {} up ({}s)",
            brought_up.len(),
            if brought_up.len() == 1 { "" } else { "s" },
            if brought_up.len() == 1 {
                "stays"
            } else {
                "stay"
            },
            confirm.as_secs()
        ),
    );
    std::thread::sleep(confirm);
    let known = session.manager.show(&brought_up)?;
    let down: Vec<&UnitState> = known
        .iter()
        .filter(|state| brought_up.contains(&state.id))
        .filter(|state| !(state.active_state == "active" && state.sub_state != "auto-restart"))
        .collect();
    let up = |units: &[String]| {
        units
            .iter()
            .filter(|unit| !down.iter().any(|state| &state.id == *unit))
            .count()
    };
    let stayed = Stayed {
        started: up(started),
        restarted: up(restarted),
        down: down
            .iter()
            .map(|state| (state.id.clone(), what_became_of(state)))
            .collect(),
    };
    for state in &down {
        session.shell.warning(format!(
            "{} did not stay up: {}",
            state.id,
            what_became_of(state)
        ));
    }
    Ok(stayed)
}

/// Wait for the services with checks, brought up at `since`, until they are
/// healthy: their checks run when due, until each had the time its file gives
/// it, `cap` at most, counted from `since`: what the confirm wait before took
/// comes out of it, and where that is all of it they are looked at once and
/// not waited for. One that is not healthy by then is said with a warning, and
/// comes back with why. Nothing is run where no time is given at all.
fn waited_healthy(
    session: &Session,
    units: &[&Unit],
    cap: Option<Duration>,
    since: Instant,
) -> CliResult<Vec<(String, String)>> {
    if units.is_empty() {
        return Ok(Vec::new());
    }
    let names: Vec<String> = units.iter().map(|unit| unit.unit.clone()).collect();
    let at_most = units
        .iter()
        .filter_map(|unit| unit.health.as_ref().map(Health::budget))
        .max()
        .unwrap_or_default();
    let at_most = cap.map_or(at_most, |cap| at_most.min(cap));
    if at_most.is_zero() {
        return Ok(Vec::new());
    }
    let until = since + at_most;
    let left = until.saturating_duration_since(Instant::now());
    if !left.is_zero() {
        let seconds = left.as_millis().div_ceil(1000);
        session.shell.status(
            "Waiting",
            format!(
                "for {} to become healthy (at most {seconds}s)",
                join(&names)
            ),
        );
    }
    let cache = session.cache.clone().or_else(health::cache);
    let verdicts = loop {
        let states = session.manager.show(&names)?;
        let verdicts = health::look(units, &states, session.manager.as_ref(), cache.as_deref());
        // Still starting, and their next run.
        let waiting: Vec<Option<Duration>> = units
            .iter()
            .filter_map(|unit| verdicts.get(&unit.unit))
            .filter(|verdict| verdict.state == health::State::Starting)
            .map(|verdict| {
                verdict
                    .next
                    .and_then(|next| next.duration_since(SystemTime::now()).ok())
            })
            .collect();
        if waiting.is_empty() {
            break verdicts;
        }
        // The time is up: where they stand now is what is said.
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break verdicts;
        }
        let nap = waiting
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(Duration::from_secs(1))
            .min(left);
        std::thread::sleep(nap);
    };
    Ok(units
        .iter()
        .filter_map(|unit| verdicts.get(&unit.unit))
        .filter(|verdict| verdict.state != health::State::Healthy)
        .map(|verdict| {
            let why = verdict.said().unwrap_or_default();
            session
                .shell
                .warning(format!("{} did not become healthy: {why}", verdict.unit));
            (verdict.unit.clone(), why)
        })
        .collect())
}

/// What became of a service that did not stay up, in a few words: `exited
/// with status 3, restarting`, `killed by signal 9, failed`.
fn what_became_of(state: &UnitState) -> String {
    let mut said = Vec::new();
    if let Some(exit) = &state.exit {
        said.push(exit.said());
    }
    if state.sub_state == "auto-restart" {
        said.push("restarting".to_string());
    } else if state.active_state == "failed" {
        said.push("failed".to_string());
    } else {
        said.push(state.active_state.clone());
    }
    said.join(", ")
}

/// The services among `chosen`, each after those of `units` that it requires,
/// as far as they are among them too; the rest as written. What requires the
/// other in a circle comes as written.
fn in_order(units: &[Unit], chosen: &[String]) -> Vec<String> {
    fn first(units: &[Unit], chosen: &[String], unit: &str, order: &mut Vec<String>) {
        if order.iter().any(|done| done == unit) || !chosen.iter().any(|name| name == unit) {
            return;
        }
        // Down before what it requires, so that a circle ends, and up again
        // under it.
        order.push(unit.to_string());
        let itself = order.len() - 1;
        let required: Vec<String> = units
            .iter()
            .find(|candidate| candidate.unit == unit)
            .map(|unit| unit.requires.clone())
            .unwrap_or_default();
        // What a unit requires is named as its manager knows it: a label
        // under launchd, where the services here are named as units.
        for name in &required {
            let required = units
                .iter()
                .find(|candidate| candidate.flavour.identity(&candidate.unit) == *name)
                .map(|unit| unit.unit.clone());
            if let Some(required) = required {
                first(units, chosen, &required, order);
            }
        }
        let unit = order.remove(itself);
        order.push(unit);
    }
    let mut order = Vec::new();
    for unit in chosen {
        first(units, chosen, unit, &mut order);
    }
    order
}

/// Take out of what `apply` would enable or start the services that are up
/// as their files want them already, and count them as settled. A service
/// that runs a unit file written again in this run is restarted instead: it
/// still runs what the file said before, and so does one whose package was
/// built just before, `rebuilt`. It is enabled too where the file says so and
/// it is not, and one that starts only on demand is left running.
fn settle(manager: &dyn Manager, installed: &mut Installed, rebuilt: &[String]) {
    let Some(known) = manager.known(&installed.units) else {
        return;
    };
    let running = |unit: &String| {
        known
            .iter()
            .any(|state| state.id == *unit && state.active_state == "active")
    };
    let enabled = |unit: &String| {
        known
            .iter()
            .any(|state| state.id == *unit && state.unit_file_state == "enabled")
    };
    let mut restart = Vec::new();
    let mut takes_change = |unit: &String| {
        let runs_the_old_file =
            running(unit) && (installed.written.contains(unit) || rebuilt.contains(unit));
        if runs_the_old_file {
            restart.push(unit.clone());
        }
        runs_the_old_file
    };

    installed.enable_now.retain(|unit| {
        if takes_change(unit) {
            return !enabled(unit);
        }
        if running(unit) && enabled(unit) {
            installed.settled.push(unit.clone());
            return false;
        }
        true
    });
    installed.start_only.retain(|unit| {
        if takes_change(unit) {
            return false;
        }
        if running(unit) {
            installed.settled.push(unit.clone());
            return false;
        }
        true
    });
    // One kept running that is on the boot already is not enabled again: the
    // manager made it so, and only root may say so once more.
    installed.enable_only.retain(|unit| !enabled(unit));
    // One that starts only on demand is left to whoever started it, unless
    // its unit file changed: then it is restarted, and left running.
    for unit in &installed.deferred_start {
        takes_change(unit);
    }
    // One kept running whose file changed, which said yes to the stop, is
    // restarted whether it runs or not.
    for unit in &installed.restart {
        if !restart.contains(unit) {
            restart.push(unit.clone());
        }
    }
    // One whose package was built is restarted where it runs, kept running
    // or not: what it runs is new.
    for unit in rebuilt {
        if installed.units.contains(unit) && running(unit) && !restart.contains(unit) {
            restart.push(unit.clone());
        }
    }
    installed.restart = restart;
}

/// Stop, disable and remove the services. A service that is kept running
/// stays unless `--all` was given, or it is among the services named; one
/// whose unit file is not in place is not installed, and is said so.
pub fn uninstall(session: &Session, units: &[Unit]) -> CliResult<()> {
    let kept = kept(units, session.include_manual, session.chosen);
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
    let in_place = installed(session.manager.as_ref(), &directories, units);
    let (present, absent): (Vec<String>, Vec<String>) = removed
        .iter()
        .cloned()
        .partition(|unit| in_place.contains(unit));
    if present.is_empty() {
        session.shell.note(format!(
            "nothing to uninstall: {} {} not installed",
            join(&absent),
            is_are(&absent)
        ));
        return Ok(());
    }
    if !absent.is_empty() {
        session
            .shell
            .note(format!("not installed: {}", join(&absent)));
    }

    session.manager.take_down(&present);
    for unit in &present {
        remove_unit_file(session, &directories, unit)?;
    }
    session.manager.reload()?;
    session.manager.forget_failures();
    if session.manager.is_dry_run() {
        // The planned commands have said everything there is to say.
        session
            .shell
            .status("Finished", "dry run: nothing was changed");
    } else {
        session
            .shell
            .status("Finished", format!("uninstalled {}", join(&present)));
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
    session.manager.take_down(units);
    for unit in units {
        remove_unit_file(session, directories, unit)?;
    }
    session.manager.reload()?;
    session.manager.forget_failures();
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
    if session.manager.is_dry_run() {
        session
            .shell
            .status("Planned", format!("remove {}", join(&names)));
        return Ok(());
    }
    session.manager.take_down(&names);
    for unit in &names {
        remove_unit_file(session, directories, unit)?;
    }
    session.manager.reload()?;
    session.manager.forget_failures();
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
    unit_file_in(&unit.unit_dir, &unit.unit, unit.flavour)
}

/// Where the file of a unit goes, by the name its manager files it under:
/// `talker.service` under systemd, `talker.plist` under launchd.
fn unit_file_in(directory: &Path, unit: &str, flavour: Flavour) -> PathBuf {
    directory.join(flavour.file_name(&flavour.identity(unit)))
}

/// The unit file of `unit`, in whichever of `directories` it is.
fn unit_file_of(directories: &[PathBuf], unit: &str, flavour: Flavour) -> Option<PathBuf> {
    directories
        .iter()
        .map(|directory| unit_file_in(directory, unit, flavour))
        .find(|path| path.exists())
}

/// Where a service writes its log under launchd, which has no journal:
/// `talker.log`, by its label, in the directory its file names.
pub fn log_file(unit: &Unit) -> PathBuf {
    unit.log_dir
        .join(format!("{}.log", unit.flavour.identity(&unit.unit)))
}

fn remove_unit_file(session: &Session, directories: &[PathBuf], unit: &str) -> CliResult<()> {
    let flavour = session.manager.flavour();
    let Some(unit_file) = unit_file_of(directories, unit, flavour) else {
        return Ok(());
    };
    if session.manager.is_dry_run() {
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

fn write_unit(session: &Session, unit_file: &Path, content: &str, unit: &Unit) -> CliResult<()> {
    if session.manager.is_dry_run() {
        session.shell.status(
            "Planned",
            format!("write {} to {}", unit.unit, unit_file.display()),
        );
        return Ok(());
    }
    if let Some(parent) = unit_file.parent() {
        std::fs::create_dir_all(parent).map_err(|error| denied(error, unit_file))?;
    }
    if unit.flavour == Flavour::Launchd {
        prepare_log(session, unit)?;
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

/// Under launchd the service writes its log to a file of its own, which has
/// to be there before launchd opens it: the directory of the logs, and an
/// empty file. Written by root, it is root's until it is given to the user
/// of the service.
fn prepare_log(session: &Session, unit: &Unit) -> CliResult<()> {
    let log = log_file(unit);
    if let Some(directory) = log.parent() {
        std::fs::create_dir_all(directory).map_err(|error| denied(error, directory))?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)
        .map_err(|error| denied(error, &log))?;
    if uzers::get_effective_uid() == 0
        && let Some(account) = uzers::get_user_by_name(&unit.user)
    {
        let group = unit
            .group
            .as_deref()
            .and_then(uzers::get_group_by_name)
            .map_or(account.primary_group_id(), |group| group.gid());
        std::os::unix::fs::chown(&log, Some(account.uid()), Some(group)).map_err(|error| {
            anyhow::Error::new(error).context(format!(
                "could not give {} to {}",
                log.display(),
                unit.user
            ))
        })?;
    }
    session
        .shell
        .verbose_status("Logging", log.display().to_string());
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
    let on_disk = inspect(&deployed, unit.flavour);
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

    if session.manager.is_dry_run() {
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
