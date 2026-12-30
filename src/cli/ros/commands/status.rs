//! `rbm status`: what the services are doing. This workspace's group comes first,
//! then the rest of the family after a divider; `--machine` shows every unit of
//! rbm's on this machine, grouped by the file it came from. A service that the
//! manager starts again after a failure is restarting, which counts as a failure;
//! every line says how long the service has been up, and a failing one how its
//! last run ended and where its logs are. A service with health checks has a
//! `HEALTH` column, which says where its checks stand, and one that is unhealthy
//! why. The columns are as wide as their widest cell, and in a narrow terminal
//! the right-hand ones are cut short. With
//! `--json` the same services come as one document for a tool to read. With
//! `--watch` all of it is drawn again every second until Ctrl+C, and with
//! `--check` the exit code says whether `rbm apply` would change something.

use std::collections::{HashMap, HashSet};
use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::anyhow;
use crossterm::Command;
use crossterm::cursor::MoveTo;
use crossterm::terminal::{Clear, ClearType};
use serde::Serialize;

use crate::cli::args::Options;
use crate::cli::color::ColorText;
use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::commands::submodule;
use crate::cli::ros::config::{Family, Flavour, Policy, Unit, Workspace, stem};
use crate::cli::ros::deploy;
use crate::cli::ros::deploy::Manager;
use crate::cli::ros::deploy::registry::{Managed, Registry};
use crate::cli::ros::deploy::{Exit, UnitState};
use crate::cli::ros::health::{self, Verdict};
use crate::cli::shell::{Detail, ResultList, Shell, StatusStyle};

use super::{locate, machine, manager, pass_on, require_journal};

/// How still a watch is between two drawings.
const EVERY_SECOND: Duration = Duration::from_secs(1);

/// What `--check` exits with where `rbm apply` would change something: the
/// code a script looks for, as `--long` passes on that of the manager.
const EXIT_NOT_AS_WANTED: i32 = 1;

/// What the options of `status` ask for.
#[derive(Debug, Clone, Copy)]
pub(super) struct How {
    /// The full status of the manager, passed on as it is.
    pub long: bool,
    /// Every unit rbm manages on the machine, whichever file declares it.
    pub machine: bool,
    /// One JSON document, for a tool to read.
    pub json: bool,
    /// Again every second, until Ctrl+C.
    pub watch: bool,
    /// Exit with 1 where `rbm apply` would change something.
    pub check: bool,
}

pub(super) fn run(
    options: &Options,
    shell: &Shell,
    requested: &[String],
    how: How,
) -> CliResult<()> {
    let How {
        long,
        machine,
        json,
        watch,
        check,
    } = how;
    if machine {
        // `--check` is refused with `--machine`: a unit rbm wrote is not read
        // from its file here, and so cannot be asked what that wants.
        return showing(shell, watch, false, || {
            machine_status(shell, options, long, json).map(|_| true)
        });
    }
    let family = locate(options, shell)?;
    let flavour = family.flavour()?;
    let manager = manager(shell, options, family.unit_dirs(), flavour);
    let groups = shown(&family, requested)?;
    let units: Vec<Unit> = groups
        .iter()
        .flat_map(|(units, _)| units.iter().cloned())
        .collect();
    if units.is_empty() {
        if json {
            // Nothing runs yet, but the family is there to be told of.
            shell.result_json(&document(Some(&family), &[], &[], &Verdicts::new()));
        } else {
            shell.result("No services found");
        }
        return Ok(());
    }
    let names: Vec<String> = units.iter().map(|unit| unit.unit.clone()).collect();
    if long {
        // `systemctl status` reads the journal, and exits non-zero for a unit
        // that is not running; that is passed on for scripts. launchd keeps
        // no journal, and anyone may ask it.
        if flavour == Flavour::Systemd {
            require_journal(shell, "status --long")?;
        }
        return pass_on(manager.status(&names, 100)?);
    }
    // What `apply` asks before it takes root, for the services shown: a
    // service named is one to look at whatever its file keeps from a group.
    let chosen = !requested.is_empty();
    showing(shell, watch, check, || {
        let states = manager.show(&names)?;
        let verdicts = looked(manager.as_ref(), &units, &states);
        if json {
            shell.result_json(&document(Some(&family), &units, &states, &verdicts));
        } else {
            render_status(shell, &groups, &states, &verdicts);
        }
        as_wanted(manager.as_ref(), &units, options.all, chosen, check)
    })
}

/// Where the services with checks stand, by unit.
type Verdicts = HashMap<String, Verdict>;

/// Look at the services with checks, for what is drawn of them; nothing is
/// run on a dry run, and nothing is looked at where no service has checks.
fn looked(manager: &dyn Manager, units: &[Unit], states: &[UnitState]) -> Verdicts {
    if manager.is_dry_run() || !units.iter().any(|unit| unit.health.is_some()) {
        return Verdicts::new();
    }
    let shown: Vec<&Unit> = units.iter().collect();
    health::look(&shown, states, manager, health::cache().as_deref())
}

/// Whether every service is as its file wants, which is all `--check` adds:
/// [`deploy::settled`] is what `apply` asks to find its work done. Where it is
/// not so, the error says what to do, with the code a script looks for.
fn as_wanted(
    manager: &dyn Manager,
    units: &[Unit],
    all: bool,
    chosen: bool,
    check: bool,
) -> CliResult<bool> {
    if !check || deploy::settled(manager, units, all, chosen) {
        return Ok(true);
    }
    Err(CliError::new(
        anyhow!("not every service is as its file wants"),
        EXIT_NOT_AS_WANTED,
    )
    .help("run `rbm apply`"))
}

/// `draw` once, or with `watch` again every second until Ctrl+C. What `draw`
/// says is whether every service is as its file wants; where it is not, the
/// error is for the exit code.
fn showing(
    shell: &Shell,
    watch: bool,
    check: bool,
    mut draw: impl FnMut() -> CliResult<bool>,
) -> CliResult<()> {
    if watch {
        watching(shell, EVERY_SECOND, check, draw)
    } else {
        draw().map(|_| ())
    }
}

/// The watch: `draw`, and again `every` until Ctrl+C, the screen cleared
/// first where the output goes to a terminal. It ends well, and what was drawn
/// last stays on the screen; with `--check` the exit code is that of the last
/// drawing.
fn watching(
    shell: &Shell,
    every: Duration,
    check: bool,
    mut draw: impl FnMut() -> CliResult<bool>,
) -> CliResult<()> {
    ENDED.store(false, Ordering::Relaxed);
    catch_ctrl_c();
    let screen = std::io::stdout().is_terminal();
    let mut as_wanted = true;
    loop {
        if screen {
            shell.result_raw(&cleared());
        }
        match draw() {
            Ok(drawn) => as_wanted = drawn,
            // Said under the table, and again a second later: the code is
            // kept for the end of the watch.
            Err(error) if error.exit_code() == EXIT_NOT_AS_WANTED => {
                error.render(shell);
                as_wanted = false;
            }
            // Ctrl+C reaches the manager's process as well, so that asking it
            // may fail: that is the end of the watch, not an error.
            Err(error) if ended() => break,
            Err(error) => return Err(error),
        }
        std::thread::sleep(every);
        if ended() {
            break;
        }
    }
    if check && !as_wanted {
        Err(CliError::reported(EXIT_NOT_AS_WANTED))
    } else {
        Ok(())
    }
}

/// Whether Ctrl+C came since the watch began.
static ENDED: AtomicBool = AtomicBool::new(false);

fn ended() -> bool {
    ENDED.load(Ordering::Relaxed)
}

/// What the signal's handler does, and all it may do: note that it came.
extern "C" fn noted(_: libc::c_int) {
    ENDED.store(true, Ordering::Relaxed);
}

/// Ctrl+C ends the watch instead of rbm: the signal is caught, and noted.
fn catch_ctrl_c() {
    // SAFETY: the handler only stores a flag, which is allowed from one.
    unsafe {
        libc::signal(libc::SIGINT, noted as *const () as libc::sighandler_t);
    }
}

/// What clears the screen and brings the cursor home, as crossterm spells it.
fn cleared() -> String {
    let mut spelled = String::new();
    let _ = Clear(ClearType::All).write_ansi(&mut spelled);
    let _ = MoveTo(0, 0).write_ansi(&mut spelled);
    spelled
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

/// What a service is doing, as the label of its line says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Active,
    Changing,
    Failed,
    Inactive,
    /// The manager starts it again after a failure, and waits to.
    Restarting,
    /// The unit file is not in place.
    Missing,
}

impl State {
    /// From what the manager says of `unit`; a unit it does not know is not
    /// installed. A restart loop is told by its sub state, whatever the
    /// active one says.
    fn of(unit: &str, states: &[UnitState]) -> Self {
        let Some(known) = known(unit, states) else {
            return Self::Missing;
        };
        match (known.active_state.as_str(), known.sub_state.as_str()) {
            (_, "auto-restart") => Self::Restarting,
            ("active", _) => Self::Active,
            ("failed", _) => Self::Failed,
            ("activating" | "reloading" | "deactivating", _) => Self::Changing,
            _ => Self::Inactive,
        }
    }

    /// Whether the service fails, for good or in a restart loop.
    fn is_bad(self) -> bool {
        matches!(self, Self::Failed | Self::Restarting)
    }

    fn label(self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Changing => "CHANGING",
            Self::Failed => "FAILED",
            Self::Inactive => "INACTIVE",
            Self::Restarting => "RESTARTING",
            Self::Missing => "MISSING",
        }
    }

    fn style(self) -> StatusStyle {
        match self {
            Self::Active => StatusStyle::Success,
            Self::Changing => StatusStyle::Warning,
            Self::Failed | Self::Missing | Self::Restarting => StatusStyle::Error,
            Self::Inactive => StatusStyle::Muted,
        }
    }

    /// As `--json` names it.
    fn as_json(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Changing => "changing",
            Self::Failed => "failed",
            Self::Inactive => "inactive",
            Self::Restarting => "restarting",
            Self::Missing => "missing",
        }
    }
}

/// What to do about a unit, where there is something: `run \`rbm apply\`` for
/// one that is not installed, and where its logs are for one that fails.
fn hint_of(
    unit: &str,
    state: State,
    known: Option<&UnitState>,
    verdict: Option<&Verdict>,
) -> Option<String> {
    let failing = verdict.and_then(|verdict| verdict.unhealthy());
    match state {
        State::Missing => Some("run `rbm apply`".to_string()),
        _ if state.is_bad() || failing.is_some() => Some(bad_hint(unit, known, failing)),
        _ => None,
    }
}

/// What the manager says of a unit that is installed.
fn known<'a>(unit: &str, states: &'a [UnitState]) -> Option<&'a UnitState> {
    states
        .iter()
        .find(|state| state.id == unit)
        .filter(|state| state.load_state != "not-found")
}

/// How long the service has been active, in the room of the `Up` column:
/// `12s`, `5m`, `3h04m`, `2d`; nothing where it is not.
fn up_for(state: Option<std::time::Duration>) -> String {
    let Some(up) = state else {
        return "-".to_string();
    };
    let seconds = up.as_secs();
    match () {
        _ if seconds < 60 => format!("{seconds}s"),
        _ if seconds < 3_600 => format!("{}m", seconds / 60),
        _ if seconds < 86_400 => format!("{}h{:02}m", seconds / 3_600, seconds % 3_600 / 60),
        _ => format!("{}d", seconds / 86_400),
    }
}

/// What to do about a service that is not running as its file wants, in the
/// room of the last column: how its last run ended, how often the manager
/// started it again, why its checks fail, and where its logs are.
fn bad_hint(unit: &str, known: Option<&UnitState>, failing: Option<String>) -> String {
    let mut said = Vec::new();
    said.extend(failing);
    if let Some(known) = known {
        said.extend(known.exit.as_ref().map(Exit::short));
        match known.restarts {
            Some(1) => said.push("restarted once".to_string()),
            Some(count) if count > 1 => said.push(format!("restarted {count} times")),
            _ => {}
        }
    }
    let logs = format!("rbm logs {}", stem(unit));
    if said.is_empty() {
        logs
    } else {
        format!("{} · {logs}", said.join(", "))
    }
}

/// One row of the text: its state, and what came of its unit file, how long
/// it has been up, what its file says of it, and what to do about it.
struct Row<'a> {
    state: &'static str,
    style: StatusStyle,
    file: &'a str,
    up: String,
    /// Where its checks stand, and the color that says it; `None` where the
    /// service has none or is not running.
    health: Option<(&'static str, StatusStyle)>,
    description: &'a str,
    hint: String,
}

impl Row<'_> {
    /// The cells after the unit, in the order of the columns; with `health`,
    /// the `HEALTH` column after `Up`, for every row of a table where one
    /// service has checks.
    fn cells(&self, health: bool) -> Vec<Detail> {
        let mut cells = vec![Detail::plain(self.file), Detail::plain(self.up.clone())];
        if health {
            cells.push(match self.health {
                Some((label, style)) => Detail::styled(label, style),
                None => Detail::plain("-"),
            });
        }
        cells.extend([
            Detail::plain(self.description),
            Detail::plain(self.hint.clone()),
        ]);
        cells
    }
}

/// The row of `unit`: its state, what became of its unit file, how long it
/// has been up, its description or the one its file gives where the manager
/// has none, as launchd does not, and what to do about it. A unit that is not
/// installed says that, and what to run.
fn row_of<'a>(
    unit: &str,
    states: &'a [UnitState],
    description: &'a str,
    verdict: Option<&Verdict>,
) -> Row<'a> {
    let state = State::of(unit, states);
    let Some(known) = known(unit, states) else {
        return Row {
            state: state.label(),
            style: state.style(),
            file: "not installed",
            up: "-".to_string(),
            health: None,
            description: "",
            hint: "run `rbm apply`".to_string(),
        };
    };
    // What became of the unit file, as against a unit that is not installed.
    let file = match known.unit_file_state.as_str() {
        "enabled" => "installed, enabled",
        "disabled" => "installed, disabled",
        "" => "-",
        other => other,
    };
    let said = if known.description.is_empty() {
        description
    } else {
        known.description.as_str()
    };
    Row {
        state: state.label(),
        style: state.style(),
        file,
        up: up_for(known.active_for),
        health: verdict
            .filter(|verdict| verdict.running())
            .map(|verdict| (verdict.state.label(), verdict.state.style())),
        description: said,
        hint: hint_of(unit, state, Some(known), verdict).unwrap_or_default(),
    }
}

/// The counts of the first line of the text, as `--json` writes them.
#[derive(Debug, Serialize)]
struct Summary {
    services: usize,
    active: usize,
    inactive: usize,
    /// With the restarting ones, so that the counts add up to the services.
    failed: usize,
    /// How many of the failed ones are in a restart loop.
    restarting: usize,
    changing: usize,
}

impl Summary {
    fn of(states: impl Iterator<Item = State>) -> Self {
        let mut summary = Self {
            services: 0,
            active: 0,
            inactive: 0,
            failed: 0,
            restarting: 0,
            changing: 0,
        };
        for state in states {
            summary.services += 1;
            match state {
                State::Active => summary.active += 1,
                State::Changing => summary.changing += 1,
                State::Failed => summary.failed += 1,
                State::Restarting => {
                    summary.failed += 1;
                    summary.restarting += 1;
                }
                State::Inactive | State::Missing => summary.inactive += 1,
            }
        }
        summary
    }
}

/// What the services are doing, as `--json` writes it.
#[derive(Debug, Serialize)]
struct Status {
    summary: Summary,
    /// The workspace the command ran on; left out with `--machine`.
    #[serde(skip_serializing_if = "Option::is_none")]
    workspace: Option<PathBuf>,
    /// In the order of the text: this workspace's tree first, then the rest of
    /// the family.
    services: Vec<Service>,
    /// Every workspace of the family with the directories it registers; left
    /// out with `--machine`.
    #[serde(skip_serializing_if = "Option::is_none")]
    workspaces: Option<Vec<Block>>,
}

/// One service as `--json` writes it: what its file says, then everything
/// the manager says of its unit.
#[derive(Debug, Serialize)]
struct Service {
    /// The name it is called by on the command line.
    name: String,
    /// The unit file.
    unit: String,
    /// The `rbm.toml` that declares it.
    from: PathBuf,
    description: Option<String>,
    command: Option<String>,
    /// `active`, `changing`, `failed`, `inactive`, `restarting` or `missing`.
    state: &'static str,
    /// What the manager says beyond the state, as `running`, `dead` or
    /// `auto-restart`; `None` when the unit is not installed.
    sub_state: Option<String>,
    /// `active`, `inactive`, `activating` or `failed`, as the manager says.
    active_state: Option<String>,
    /// `loaded` or `not-found`, as the manager says of the unit.
    load_state: Option<String>,
    /// `enabled`, `disabled` or `static`, as the manager says of the unit
    /// file; `None` when there is none.
    unit_file_state: Option<String>,
    /// How long the service has been active, in seconds; `None` where it is
    /// not.
    active_for_seconds: Option<u64>,
    /// How many times the manager started the service again after a failure;
    /// `None` where it keeps no count, or has no unit.
    restarts: Option<u32>,
    /// What the last run ended in, as the manager says: `success`,
    /// `exit-code`, `signal` or another word of its; `None` where it says
    /// nothing.
    result: Option<String>,
    /// How the main process of the last run ended, `{"status": 3}` or
    /// `{"signal": "9"}`; `None` where it has not run, ended well, or the
    /// manager does not say.
    exit: Option<Exit>,
    /// `auto` or `manual`: whether the commands that take no names start it.
    start: Option<Policy>,
    /// `auto` or `manual`: whether they stop it.
    stop: Option<Policy>,
    /// Whether the file has it start on boot.
    enable: Option<bool>,
    /// The units that must be up first.
    requires: Option<Vec<String>>,
    /// Where its checks stand; `None` where the service has none.
    health: Option<Health>,
    /// What to do about the unit, where there is something.
    hint: Option<String>,
}

/// What the checks of a service came to, as `--json` writes it.
#[derive(Debug, Serialize)]
struct Health {
    /// `starting`, `healthy` or `unhealthy`.
    status: health::State,
    /// Why the checks of the last run failed.
    failing: Vec<String>,
    /// How many runs failed in a row.
    failures: u32,
}

impl Health {
    fn of(verdict: &Verdict) -> Self {
        Self {
            status: verdict.state,
            failing: verdict.failing.clone(),
            failures: verdict.failures,
        }
    }
}

impl Service {
    /// A service with everything its file says, and what the manager says of
    /// its unit and its checks.
    fn of(unit: &Unit, states: &[UnitState], verdicts: &Verdicts) -> Self {
        let state = State::of(&unit.unit, states);
        let known = known(&unit.unit, states);
        let verdict = verdicts.get(&unit.unit);
        Self {
            name: unit.name.clone(),
            unit: unit.unit.clone(),
            from: unit.origin.clone(),
            description: unit.description.clone(),
            command: Some(unit.command.clone()),
            state: state.as_json(),
            sub_state: known.map(|known| known.sub_state.clone()),
            active_state: known.map(|known| known.active_state.clone()),
            load_state: known.map(|known| known.load_state.clone()),
            unit_file_state: known.and_then(|known| {
                (!known.unit_file_state.is_empty()).then(|| known.unit_file_state.clone())
            }),
            active_for_seconds: known
                .and_then(|known| known.active_for)
                .map(|up| up.as_secs()),
            restarts: known.and_then(|known| known.restarts),
            result: known.and_then(|known| known.result.clone()),
            exit: known.and_then(|known| known.exit.clone()),
            start: Some(unit.start),
            stop: Some(unit.stop),
            enable: Some(unit.enable),
            requires: Some(unit.requires.clone()),
            health: verdict.map(Health::of),
            hint: hint_of(&unit.unit, state, known, verdict),
        }
    }

    /// A unit rbm wrote, with what the manager says of it: the file it came
    /// from, and nothing of what that file says.
    fn managed(managed: &Managed, states: &[UnitState]) -> Self {
        let state = State::of(&managed.unit, states);
        let known = known(&managed.unit, states);
        Self {
            name: stem(&managed.unit).to_string(),
            unit: managed.unit.clone(),
            from: managed.origin.clone(),
            description: known
                .map(|known| known.description.clone())
                .filter(|description| !description.is_empty()),
            command: None,
            state: state.as_json(),
            sub_state: known.map(|known| known.sub_state.clone()),
            active_state: known.map(|known| known.active_state.clone()),
            load_state: known.map(|known| known.load_state.clone()),
            unit_file_state: known.and_then(|known| {
                (!known.unit_file_state.is_empty()).then(|| known.unit_file_state.clone())
            }),
            active_for_seconds: known
                .and_then(|known| known.active_for)
                .map(|up| up.as_secs()),
            restarts: known.and_then(|known| known.restarts),
            result: known.and_then(|known| known.result.clone()),
            exit: known.and_then(|known| known.exit.clone()),
            start: None,
            stop: None,
            enable: None,
            requires: None,
            health: None,
            hint: hint_of(&managed.unit, state, known, None),
        }
    }
}

/// A workspace of the family as `--json` writes it, with the directories it
/// registers.
#[derive(Debug, Serialize)]
struct Block {
    directory: PathBuf,
    /// Its `rbm.toml`.
    file: PathBuf,
    /// Whether it is the workspace the command ran on.
    own: bool,
    /// Its entries in `submodules`, with what stands in each.
    submodules: Vec<submodule::Registered>,
}

impl Block {
    fn of(workspace: &Workspace, own: bool) -> Self {
        Self {
            directory: workspace.directory.clone(),
            file: workspace.path.clone(),
            own,
            submodules: workspace
                .file
                .submodules
                .iter()
                .map(|path| submodule::registered(&workspace.directory, path))
                .collect(),
        }
    }
}

/// The services with what the manager says of them, and every workspace of
/// the family that declares one of them; all of them when none is declared,
/// as nothing runs yet.
fn document(
    family: Option<&Family>,
    units: &[Unit],
    states: &[UnitState],
    verdicts: &Verdicts,
) -> Status {
    let declared: HashSet<PathBuf> = units.iter().map(|unit| unit.origin.clone()).collect();
    let workspaces = family
        .into_iter()
        .flat_map(|family| family.tree.iter().chain(&family.others))
        .filter(|workspace| declared.is_empty() || declared.contains(&workspace.key()))
        .map(|workspace| Block::of(workspace, workspace.key() == family.unwrap().own.key()))
        .collect();
    Status {
        summary: Summary::of(units.iter().map(|unit| State::of(&unit.unit, states))),
        workspace: family.map(|family| family.own.directory.clone()),
        services: units
            .iter()
            .map(|unit| Service::of(unit, states, verdicts))
            .collect(),
        workspaces: family.map(|_| workspaces),
    }
}

/// Every unit rbm manages on this machine, grouped by the file it came from.
fn machine_status(shell: &Shell, options: &Options, long: bool, json: bool) -> CliResult<()> {
    let (directories, flavour) = machine(options, shell)?;
    let registry = Registry::read(&directories);
    if registry.all().is_empty() {
        if json {
            shell.result_json(&Status {
                summary: Summary::of(std::iter::empty()),
                workspace: None,
                services: Vec::new(),
                workspaces: None,
            });
        } else {
            shell.result("No services found");
        }
        return Ok(());
    }
    let names: Vec<String> = registry
        .all()
        .iter()
        .map(|managed| managed.unit.clone())
        .collect();
    let manager = manager(shell, options, directories, flavour);
    if long {
        if flavour == Flavour::Systemd {
            require_journal(shell, "status --long")?;
        }
        return pass_on(manager.status(&names, 100)?);
    }
    let states = manager.show(&names)?;
    if json {
        shell.result_json(&Status {
            summary: Summary::of(names.iter().map(|unit| State::of(unit, &states))),
            workspace: None,
            services: registry
                .all()
                .iter()
                .map(|managed| Service::managed(managed, &states))
                .collect(),
            workspaces: None,
        });
        return Ok(());
    }
    let summary = Summary::of(names.iter().map(|unit| State::of(unit, &states)));
    let color = shell.result_color();
    shell.result(summary_line(&summary, color));
    shell.result_list_separator();
    let mut list = ResultList::new();
    let mut origin: Option<&std::path::Path> = None;
    for managed in registry.all() {
        if origin != Some(managed.origin.as_path()) {
            list.group(managed.origin.clone());
            origin = Some(managed.origin.as_path());
        }
        let row = row_of(&managed.unit, &states, "", None);
        let cells = row.cells(false);
        list.entry_styled(row.state, &managed.unit, row.style, &cells);
    }
    shell.result_list(&list);
    Ok(())
}

/// The first line: how many services, and how many in each state.
fn summary_line(summary: &Summary, color: &ColorText) -> String {
    format!(
        "Services: {}, Active: {}, Inactive: {}, Failed: {}",
        color.cyan_bold(&summary.services.to_string()),
        color.green_bold(&summary.active.to_string()),
        color.dim(&summary.inactive.to_string()),
        color.red_bold(&summary.failed.to_string())
    )
}

/// The services with their state: this workspace's group first, then the rest of the family after a divider.
fn render_status(
    shell: &Shell,
    groups: &[(Vec<Unit>, Option<PathBuf>)],
    states: &[UnitState],
    verdicts: &Verdicts,
) {
    let summary = Summary::of(
        groups
            .iter()
            .flat_map(|(units, _)| units.iter())
            .map(|unit| State::of(&unit.unit, states)),
    );
    shell.result(summary_line(&summary, shell.result_color()));
    shell.result_list_separator();
    let mut list = ResultList::new();
    for (units, from) in groups {
        // This workspace's own group comes first; each of the others under
        // the file it comes from.
        if let Some(from) = from {
            list.group(from.clone());
        }
        // The `HEALTH` column is there where one service shown has checks.
        let health = !verdicts.is_empty();
        for unit in units {
            let row = row_of(&unit.unit, states, unit.summary(), verdicts.get(&unit.unit));
            list.entry_styled(row.state, &unit.unit, row.style, &row.cells(health));
        }
    }
    shell.result_list(&list);
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::path::PathBuf;

    use crate::cli::error::{CliError, EXIT_FAILURE};
    use crate::cli::ros::deploy;
    use crate::cli::ros::deploy::registry::Managed;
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
            restarts: None,
            active_for: None,
            result: None,
            exit: None,
        }
    }

    /// What systemd says of a service in a restart loop after 15 failures.
    fn crasher() -> UnitState {
        let mut crasher = unit(
            "crasher.service",
            "loaded",
            "activating",
            "enabled",
            "Crasher",
        );
        crasher.sub_state = "auto-restart".into();
        crasher.restarts = Some(15);
        crasher.exit = Some(Exit::Status(3));
        crasher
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

        render_status(&shell, &groups, &states, &Verdicts::new());

        assert_eq!(
            format!(
                "Services: 2, Active: 1, Inactive: 0, Failed: 1\n========================================================\n  [00] [ACTIVE] <talker.service> installed, enabled   -  Talker\n{DIVIDER}\nfrom /home/ros/perception/rbm.toml\n  [01] [FAILED] <vision.service> installed, disabled  -  Vision  rbm logs vision\n",
            ),
            result.text()
        );
    }

    #[test]
    fn a_restart_loop_is_a_failure_that_counts_and_says_where_the_logs_are() {
        let fixture = Fixture::new(concat!(
            "[[services]]\nname = \"talker\"\ncommand = \"a\"\n\n",
            "[[services]]\nname = \"crasher\"\ncommand = \"b\"\n",
        ));
        let (shell, _human, result) = captured_shell();
        let family = fixture.family();
        let units = deploy::units(&family.tree);
        let states = vec![
            unit("talker.service", "loaded", "active", "enabled", "Talker"),
            crasher(),
        ];

        render_status(&shell, &[(units.clone(), None)], &states, &Verdicts::new());

        assert_eq!(
            concat!(
                "Services: 2, Active: 1, Inactive: 0, Failed: 1\n",
                "========================================================\n",
                "  [00] [ACTIVE]     <talker.service>  installed, enabled  -  Talker\n",
                "  [01] [RESTARTING] <crasher.service> installed, enabled  -  Crasher  exit status 3, restarted 15 times · rbm logs crasher\n",
            ),
            result.text()
        );

        // The same as a tool reads it.
        let (shell, _human, result) = captured_shell();
        shell.result_json(&document(Some(&family), &units, &states, &Verdicts::new()));
        let json = result.text();
        assert!(
            json.contains("\"failed\": 1,\n    \"restarting\": 1,\n"),
            "{json}"
        );
        assert!(json.contains("\"state\": \"restarting\""), "{json}");
        assert!(
            json.contains("\"hint\": \"exit status 3, restarted 15 times · rbm logs crasher\""),
            "{json}"
        );
    }

    #[test]
    fn how_long_a_service_is_up_is_said_short() {
        use std::time::Duration;

        let up = |seconds: u64| up_for(Some(Duration::from_secs(seconds)));
        assert_eq!("12s", up(12));
        assert_eq!("5m", up(5 * 60 + 7));
        assert_eq!("3h04m", up(3 * 3_600 + 4 * 60));
        assert_eq!("2d", up(2 * 86_400 + 9 * 3_600));
        assert_eq!("-", up_for(None));
    }

    /// A watch notes Ctrl+C in one place for every watch: two at once would
    /// end each other.
    static ONE_WATCH: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn a_watch_draws_again_until_ctrl_c_and_ends_well() {
        let _one_at_a_time = ONE_WATCH.lock().unwrap();
        let (shell, _human, result) = captured_shell();
        let draws = Cell::new(0);
        let ended_by = watching(&shell, Duration::ZERO, false, || {
            draws.set(draws.get() + 1);
            shell.result(format!("draw {}", draws.get()));
            // Ctrl+C after the third drawing.
            if draws.get() == 3 {
                ENDED.store(true, Ordering::Relaxed);
            }
            Ok(true)
        });
        assert!(ended_by.is_ok());
        assert_eq!("draw 1\ndraw 2\ndraw 3\n", result.text());

        // Ctrl+C while the manager is asked fails that drawing, and ends the
        // watch all the same.
        let (shell, _human, _result) = captured_shell();
        let ended_by = watching(&shell, Duration::ZERO, false, || {
            ENDED.store(true, Ordering::Relaxed);
            Err(CliError::failure("systemctl was killed"))
        });
        assert!(ended_by.is_ok());

        // A failure of its own is an error still.
        let failed = watching(&shell, Duration::ZERO, false, || {
            Err(CliError::failure("no manager"))
        });
        assert_eq!(EXIT_FAILURE, failed.unwrap_err().exit_code());
    }

    #[test]
    fn a_watch_that_checks_ends_with_the_code_of_its_last_drawing() {
        let _one_at_a_time = ONE_WATCH.lock().unwrap();
        let not_as_wanted = || {
            Err(CliError::new(
                anyhow!("not every service is as its file wants"),
                EXIT_NOT_AS_WANTED,
            )
            .help("run `rbm apply`"))
        };
        // Said under each drawing, and the code is that of the last one.
        let (shell, human, _result) = captured_shell();
        let draws = Cell::new(0);
        let ended_by = watching(&shell, Duration::ZERO, true, || {
            draws.set(draws.get() + 1);
            if draws.get() == 3 {
                ENDED.store(true, Ordering::Relaxed);
            }
            if draws.get() < 3 {
                not_as_wanted()
            } else {
                Ok(true)
            }
        });
        assert!(ended_by.is_ok());
        assert_eq!(2, human.text().matches("not every service").count());
        assert_eq!(2, human.text().matches("help: run `rbm apply`").count());

        // The last drawing is not as wanted: the code says so, and nothing more.
        let (shell, _human, _result) = captured_shell();
        let ended_by = watching(&shell, Duration::ZERO, true, || {
            ENDED.store(true, Ordering::Relaxed);
            not_as_wanted()
        });
        assert_eq!(EXIT_NOT_AS_WANTED, ended_by.unwrap_err().exit_code());
        // Without `--check`, the same watch ends well.
        let ended_by = watching(&shell, Duration::ZERO, false, || {
            ENDED.store(true, Ordering::Relaxed);
            not_as_wanted()
        });
        assert!(ended_by.is_ok());
    }

    #[test]
    fn check_fails_where_apply_would_find_something_to_do() {
        let fixture = Fixture::new("[[services]]\nname = \"talker\"\ncommand = \"a\"\n");
        let session = fixture.session(false, false, false);
        let units = fixture.units();

        // Nothing in place: the code a script looks for, and the advice.
        let refused = as_wanted(session.manager.as_ref(), &units, false, false, true).unwrap_err();
        assert_eq!(EXIT_NOT_AS_WANTED, refused.exit_code());
        assert_eq!("not every service is as its file wants", refused.message());
        assert_eq!(Some("run `rbm apply`"), refused.help_text());
        // Not asked, nothing is refused.
        assert!(as_wanted(session.manager.as_ref(), &units, false, false, false).unwrap());

        // In place and up, as the file wants.
        deploy::install(&session, &units).unwrap();
        fixture.systemd_says(&[("talker.service", "active", "enabled")]);
        assert!(as_wanted(session.manager.as_ref(), &units, false, false, true).unwrap());
        // Up but down again: not as wanted.
        fixture.systemd_says(&[("talker.service", "inactive", "enabled")]);
        assert_eq!(
            EXIT_NOT_AS_WANTED,
            as_wanted(session.manager.as_ref(), &units, false, false, true)
                .unwrap_err()
                .exit_code()
        );
    }

    #[test]
    fn a_watch_clears_the_screen_and_comes_home() {
        assert_eq!("\x1b[2J\x1b[1;1H", cleared());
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

        render_status(&shell, &groups, &states, &Verdicts::new());

        assert_eq!(
            concat!(
                "Services: 3, Active: 1, Inactive: 2, Failed: 0\n",
                "========================================================\n",
                "  [00] [ACTIVE]   <talker.service>           installed, enabled   -  ROS 2 demo: publishes Hello World\n",
                "  [01] [INACTIVE] <infantry-chassis.service> installed, disabled  -  ROS2 Infantry Chassis Controller\n",
                "  [02] [MISSING]  <listener.service>         not installed        -                                     run `rbm apply`\n",
            ),
            result.text()
        );
    }

    /// A workspace with one service that starts only when named and one that
    /// needs another, which registers a directory without a file.
    fn nested() -> (tempfile::TempDir, Family) {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("ws");
        std::fs::create_dir_all(root.join("nowhere")).unwrap();
        std::fs::write(
            root.join("rbm.toml"),
            concat!(
                "submodules = [\"nowhere\"]\n\n",
                "[[services]]\nname = \"chassis\"\ncommand = \"a\"\nrequires = [\"power\"]\nstart = \"manual\"\n\n",
                "[[services]]\nname = \"power\"\ncommand = \"b\"\nstop = \"manual\"\nenable = false\n",
            ),
        )
        .unwrap();
        let family = Family::from(Workspace::open(&root.join("rbm.toml")).unwrap()).unwrap();
        (temp, family)
    }

    #[test]
    fn json_says_of_each_service_what_its_file_says_and_what_systemd_does() {
        let (_temp, family) = nested();
        let (shell, _human, result) = captured_shell();
        let units = deploy::units(&family.tree);

        // chassis is activating, started twice again after a failure and up
        // for an hour; power is not installed.
        let mut chassis = unit(
            "chassis.service",
            "loaded",
            "activating",
            "enabled",
            "Chassis",
        );
        chassis.restarts = Some(2);
        chassis.active_for = Some(std::time::Duration::from_secs(3_725));
        chassis.result = Some("exit-code".to_string());
        chassis.exit = Some(Exit::Status(1));
        let states = vec![chassis];
        shell.result_json(&document(Some(&family), &units, &states, &Verdicts::new()));

        let directory = family.own.directory.display().to_string();
        assert_eq!(
            format!(
                r#"{{
  "summary": {{
    "services": 2,
    "active": 0,
    "inactive": 1,
    "failed": 0,
    "restarting": 0,
    "changing": 1
  }},
  "workspace": "{directory}",
  "services": [
    {{
      "name": "chassis",
      "unit": "chassis.service",
      "from": "{directory}/rbm.toml",
      "description": null,
      "command": "a",
      "state": "changing",
      "sub_state": "running",
      "active_state": "activating",
      "load_state": "loaded",
      "unit_file_state": "enabled",
      "active_for_seconds": 3725,
      "restarts": 2,
      "result": "exit-code",
      "exit": {{
        "status": 1
      }},
      "start": "manual",
      "stop": "auto",
      "enable": true,
      "requires": [
        "power.service"
      ],
      "health": null,
      "hint": null
    }},
    {{
      "name": "power",
      "unit": "power.service",
      "from": "{directory}/rbm.toml",
      "description": null,
      "command": "b",
      "state": "missing",
      "sub_state": null,
      "active_state": null,
      "load_state": null,
      "unit_file_state": null,
      "active_for_seconds": null,
      "restarts": null,
      "result": null,
      "exit": null,
      "start": "auto",
      "stop": "manual",
      "enable": false,
      "requires": [],
      "health": null,
      "hint": "run `rbm apply`"
    }}
  ],
  "workspaces": [
    {{
      "directory": "{directory}",
      "file": "{directory}/rbm.toml",
      "own": true,
      "submodules": [
        {{
          "path": "nowhere",
          "directory": "{directory}/nowhere",
          "state": "missing"
        }}
      ]
    }}
  ]
}}
"#
            ),
            result.text()
        );
    }

    #[test]
    fn json_of_the_machine_knows_the_units_and_not_their_files() {
        let (shell, _human, result) = captured_shell();
        let mut talker = unit(
            "talker.service",
            "loaded",
            "active",
            "enabled",
            "ROS 2 demo: publishes Hello World",
        );
        talker.restarts = Some(0);
        talker.active_for = Some(std::time::Duration::from_secs(11_040));
        talker.result = Some("success".to_string());
        let states = vec![talker];
        let managed = [
            Managed {
                unit: "talker.service".to_string(),
                origin: PathBuf::from("/gone/rbm.toml"),
            },
            Managed {
                unit: "listener.service".to_string(),
                origin: PathBuf::from("/gone/rbm.toml"),
            },
        ];

        shell.result_json(&Status {
            summary: Summary::of(
                managed
                    .iter()
                    .map(|managed| State::of(&managed.unit, &states)),
            ),
            workspace: None,
            services: managed
                .iter()
                .map(|managed| Service::managed(managed, &states))
                .collect(),
            workspaces: None,
        });

        assert_eq!(
            r#"{
  "summary": {
    "services": 2,
    "active": 1,
    "inactive": 1,
    "failed": 0,
    "restarting": 0,
    "changing": 0
  },
  "services": [
    {
      "name": "talker",
      "unit": "talker.service",
      "from": "/gone/rbm.toml",
      "description": "ROS 2 demo: publishes Hello World",
      "command": null,
      "state": "active",
      "sub_state": "running",
      "active_state": "active",
      "load_state": "loaded",
      "unit_file_state": "enabled",
      "active_for_seconds": 11040,
      "restarts": 0,
      "result": "success",
      "exit": null,
      "start": null,
      "stop": null,
      "enable": null,
      "requires": null,
      "health": null,
      "hint": null
    },
    {
      "name": "listener",
      "unit": "listener.service",
      "from": "/gone/rbm.toml",
      "description": null,
      "command": null,
      "state": "missing",
      "sub_state": null,
      "active_state": null,
      "load_state": null,
      "unit_file_state": null,
      "active_for_seconds": null,
      "restarts": null,
      "result": null,
      "exit": null,
      "start": null,
      "stop": null,
      "enable": null,
      "requires": null,
      "health": null,
      "hint": "run `rbm apply`"
    }
  ]
}
"#,
            result.text()
        );
    }

    /// Where the checks of a service stand, as `status` was told.
    fn verdict(state: health::State, failing: &[&str]) -> Verdict {
        Verdict {
            unit: String::new(),
            state,
            failing: failing.iter().map(|why| why.to_string()).collect(),
            failures: usize::from(state == health::State::Unhealthy) as u32 * 3,
            total: failing.len().max(1),
            last: None,
            next: None,
        }
    }

    #[test]
    fn a_service_with_checks_has_a_health_column_and_an_unhealthy_one_says_why() {
        let fixture = Fixture::new(concat!(
            "[[services]]\nname = \"talker\"\ncommand = \"a\"\n",
            "[[services]]\nname = \"listener\"\ncommand = \"b\"\n",
            "[services.health]\n[[services.health.checks]]\nport = 8765\n",
        ));
        let (shell, _human, result) = captured_shell();
        let family = fixture.family();
        let units = deploy::units(&family.tree);
        let states = vec![
            unit("talker.service", "loaded", "active", "enabled", "Talker"),
            unit(
                "listener.service",
                "loaded",
                "active",
                "enabled",
                "Listener",
            ),
        ];
        let verdicts = Verdicts::from([(
            "listener.service".to_string(),
            verdict(health::State::Unhealthy, &["port 8765 is closed"]),
        )]);

        render_status(&shell, &[(units, None)], &states, &verdicts);

        assert_eq!(
            concat!(
                "Services: 2, Active: 2, Inactive: 0, Failed: 0\n",
                "========================================================\n",
                "  [00] [ACTIVE] <talker.service>   installed, enabled  -  -          Talker\n",
                "  [01] [ACTIVE] <listener.service> installed, enabled  -  UNHEALTHY  Listener  1 of 1 checks fail: port 8765 is closed · rbm logs listener\n",
            ),
            result.text()
        );
    }

    #[test]
    fn a_healthy_service_says_so_and_one_that_is_not_running_says_nothing_of_it() {
        let fixture = Fixture::new(concat!(
            "[[services]]\nname = \"talker\"\ncommand = \"a\"\n\n",
            "[[services]]\nname = \"crasher\"\ncommand = \"b\"\n[services.health]\n[[services.health.checks]]\nport = 1\n",
        ));
        let (shell, _human, result) = captured_shell();
        let family = fixture.family();
        let units = deploy::units(&family.tree);
        let states = vec![
            unit("talker.service", "loaded", "active", "enabled", "Talker"),
            unit("crasher.service", "loaded", "failed", "enabled", "Crasher"),
        ];
        let verdicts = Verdicts::from([
            (
                "talker.service".to_string(),
                verdict(health::State::Healthy, &[]),
            ),
            (
                "crasher.service".to_string(),
                verdict(health::State::Unhealthy, &[health::NOT_RUNNING]),
            ),
        ]);

        render_status(&shell, &[(units, None)], &states, &verdicts);

        assert_eq!(
            concat!(
                "Services: 2, Active: 1, Inactive: 0, Failed: 1\n",
                "========================================================\n",
                "  [00] [ACTIVE] <talker.service>  installed, enabled  -  HEALTHY  Talker\n",
                "  [01] [FAILED] <crasher.service> installed, enabled  -  -        Crasher  rbm logs crasher\n",
            ),
            result.text()
        );
    }

    #[test]
    fn json_says_where_the_checks_of_a_service_stand_and_nothing_where_it_has_none() {
        let fixture = Fixture::new(concat!(
            "[[services]]\nname = \"talker\"\ncommand = \"a\"\n",
            "[[services]]\nname = \"listener\"\ncommand = \"b\"\n",
            "[services.health]\n[[services.health.checks]]\nport = 8765\n",
        ));
        let (shell, _human, result) = captured_shell();
        let family = fixture.family();
        let units = deploy::units(&family.tree);
        let states = vec![
            unit("talker.service", "loaded", "active", "enabled", "Talker"),
            unit(
                "listener.service",
                "loaded",
                "active",
                "enabled",
                "Listener",
            ),
        ];
        let verdicts = Verdicts::from([(
            "listener.service".to_string(),
            verdict(health::State::Starting, &["port 8765 is closed"]),
        )]);

        shell.result_json(&document(Some(&family), &units, &states, &verdicts));

        let json = result.text();
        assert!(
            json.contains("\"health\": null,\n      \"hint\": null\n"),
            "{json}"
        );
        assert!(
            json.contains(
                "\"health\": {\n        \"status\": \"starting\",\n        \"failing\": [\n          \"port 8765 is closed\"\n        ],\n        \"failures\": 0\n      },\n      \"hint\": null\n"
            ),
            "{json}"
        );
    }
}
