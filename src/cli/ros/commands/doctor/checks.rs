//! The checks of `rbm doctor`, one function each. A check takes what it looks
//! at and returns what it came to, so that the tests pass values; the machine
//! is read in one place, by the command.

use std::path::PathBuf;

use serde::Serialize;

use crate::cli::ros::config::{Flavour, Policy, Unit, stem};
use crate::cli::ros::deploy::UnitState;
use crate::cli::ros::health::{State, Verdict};
use crate::cli::ros::inspect::distro::{Distro, Generation};

/// The variables `rbm set ros2` writes, which the shell and the services
/// should agree on.
pub(super) const DDS_VARIABLES: [&str; 3] =
    ["ROS_DOMAIN_ID", "RMW_IMPLEMENTATION", "ROS_LOCALHOST_ONLY"];

/// How a check came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Status {
    Ok,
    Warning,
    Error,
}

impl Status {
    /// The word in the brackets of a line, and the name `--json` gives it.
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

/// What a check came to: its status, what it says, what to do where there is
/// something, and what it looked at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Check {
    /// What was looked at, as `--json` names it.
    pub name: String,
    pub status: Status,
    pub message: String,
    pub help: Option<String>,
    /// What the check looked at, for `--verbose`.
    pub looked_at: Option<String>,
}

/// One check as `--json` writes it.
#[derive(Debug, Serialize)]
pub(super) struct Shown<'a> {
    pub name: &'a str,
    pub status: Status,
    pub message: &'a str,
    pub help: Option<&'a str>,
}

impl Check {
    fn new(name: &str, status: Status, message: impl Into<String>) -> Self {
        Self {
            name: name.to_string(),
            status,
            message: message.into(),
            help: None,
            looked_at: None,
        }
    }

    pub(super) fn ok(name: &str, message: impl Into<String>) -> Self {
        Self::new(name, Status::Ok, message)
    }

    pub(super) fn warning(name: &str, message: impl Into<String>, help: impl Into<String>) -> Self {
        Self {
            help: Some(help.into()),
            ..Self::new(name, Status::Warning, message)
        }
    }

    pub(super) fn error(name: &str, message: impl Into<String>, help: impl Into<String>) -> Self {
        Self {
            help: Some(help.into()),
            ..Self::new(name, Status::Error, message)
        }
    }

    pub(super) fn looking_at(mut self, what: impl Into<String>) -> Self {
        self.looked_at = Some(what.into());
        self
    }

    pub(super) fn shown(&self) -> Shown<'_> {
        Shown {
            name: &self.name,
            status: self.status,
            message: &self.message,
            help: self.help.as_deref(),
        }
    }
}

/// Whether the service manager that runs the services is there: systemd as
/// the first process of a Linux machine, launchd on a Mac. Under WSL systemd
/// is off until it is turned on, and in a container only when the container
/// was started with it; the one help covers both, as which one it is cannot
/// be told for sure. A stand-in for the manager means a test, where the first
/// process is whatever the machine has.
pub(super) fn init(
    first: Option<&str>,
    flavour: Flavour,
    stand_in: bool,
    version: Option<&str>,
) -> Check {
    if flavour == Flavour::Launchd {
        return Check::ok("manager", "launchd is running").looking_at("launchd");
    }
    let looked_at = if stand_in {
        "the stand-in for systemctl, not PID 1".to_string()
    } else {
        format!("/proc/1/comm, which says {}", first.unwrap_or("nothing"))
    };
    if !(stand_in || first == Some("systemd")) {
        return Check::error(
            "manager",
            format!(
                "systemd is not running: the first process is {}",
                first.unwrap_or("unknown")
            ),
            "under WSL run `rbm set wsl` and restart WSL; in a container, start it with systemd as PID 1",
        )
        .looking_at(looked_at);
    }
    match version {
        Some(version) => Check::ok("manager", format!("systemd {version} is running")),
        None => Check::ok("manager", "systemd is running"),
    }
    .looking_at(looked_at)
}

/// The ROS on this machine: the distribution the shell uses, else the only one
/// installed. Several installed and none chosen is said with how to choose.
/// Where there is none, a file that sources scripts gets a warning, as they
/// cannot bring in a ROS that is not there; a machine without ROS and without
/// a file is fine, and says what is true.
pub(super) fn ros(installed: &[Distro], environment: Option<Distro>, sources: usize) -> Check {
    let looked_at = "/opt/ros";
    if let Some(distro) =
        environment.or_else(|| (installed.len() == 1).then(|| installed[0].clone()))
    {
        return Check::ok(
            "ros",
            format!("{} at {}", said(&distro), distro.prefix.display()),
        )
        .looking_at(looked_at);
    }
    if !installed.is_empty() {
        let names: Vec<String> = installed.iter().map(said).collect();
        return Check::warning(
            "ros",
            format!(
                "several are installed, and this shell sources none: {}",
                names.join(", ")
            ),
            format!(
                "source one in this shell, as `source {}/setup.bash`",
                installed[0].prefix.display()
            ),
        )
        .looking_at(looked_at);
    }
    if sources == 0 {
        Check::ok("ros", "no ROS on this machine, and the file needs none").looking_at(looked_at)
    } else {
        Check::warning(
            "ros",
            "no ROS found under /opt/ros",
            "install one, or source one in this shell",
        )
        .looking_at(looked_at)
    }
}

/// `ROS 2 Jazzy`, as a line names a distribution.
fn said(distro: &Distro) -> String {
    let generation = match distro.generation {
        Generation::Ros1 => "ROS 1",
        Generation::Ros2 => "ROS 2",
    };
    let mut name = distro.name.clone();
    if let Some(first) = name.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    format!("{generation} {name}")
}

/// Without a file in reach the machine is checked alone, and one line says so.
pub(super) fn no_file() -> Check {
    Check::warning("file", "no rbm.toml here", "run `rbm init`")
}

/// Every script the file tells a service to source is there, once each. One
/// error per script that is not.
pub(super) fn scripts(missing: &[PathBuf]) -> Vec<Check> {
    missing
        .iter()
        .map(|script| {
            Check::error(
                "source-scripts",
                format!("source script {} does not exist", script.display()),
                "point `source_scripts` at a script that is there: the `setup.bash` of a ROS, or of a workspace that is built",
            )
            .looking_at(script.display().to_string())
        })
        .collect()
}

/// A workspace with packages in its sources is built: it has an
/// `install/setup.bash` to source. One that has no packages needs no build
/// and says nothing. `name` is the workspace, as `the workspace`, or the
/// directory of one below it.
pub(super) fn built(name: &str, packages: &[String], built: bool) -> Option<Check> {
    if packages.is_empty() {
        return None;
    }
    Some(
        match built {
            true => Check::ok("build", format!("{name} is built: install/setup.bash")),
            false => Check::warning("build", format!("{name} is not built"), "run `rbm build`"),
        }
        .looking_at(format!("{name}/install/setup.bash")),
    )
}

/// How the lookup of a command came out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Found {
    /// Found after sourcing.
    Yes,
    /// Why it was not.
    No(String),
    /// The scripts of its service are missing, which is an error of its own.
    NotAsked,
}

/// Every command of every service is found in a shell that sourced the
/// scripts of that service: one line, naming each one that is not. A service
/// whose scripts are missing was not asked, and does not count.
pub(super) fn commands(looked: &[(String, Found)]) -> Option<Check> {
    let asked: Vec<&(String, Found)> = looked
        .iter()
        .filter(|(_, found)| !matches!(found, Found::NotAsked))
        .collect();
    let total = asked.len();
    if total == 0 {
        return None;
    }
    let missing: Vec<String> = asked
        .iter()
        .filter_map(|(command, found)| match found {
            Found::No(why) => Some(format!("{command} ({why})")),
            _ => None,
        })
        .collect();
    let found = total - missing.len();
    if missing.is_empty() {
        return Some(Check::ok(
            "commands",
            format!("{found} of {total} commands found after sourcing"),
        ));
    }
    Some(Check::error(
        "commands",
        format!(
            "{found} of {total} commands found after sourcing; not found: {}",
            missing.join("; ")
        ),
        "build the workspace for a package of its own, or source the ROS that has the rest",
    ))
}

/// What became of the file of a unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct OnDisk {
    /// Whether the file is there at all.
    pub there: bool,
    /// Whether it reads as its file describes the service now, the lines of
    /// rbm apart.
    pub as_described: bool,
    /// Whether it is word for word what rbm would write.
    pub as_written: bool,
}

/// The manager could not be asked what it knows of the services, although it
/// runs: their state is left out of the report, which is said rather than
/// passed over in silence. `why` is what the manager answered, where it said
/// anything, as `Failed to connect to bus` in a container without one.
pub(super) fn unasked(flavour: Flavour, why: Option<&str>) -> Check {
    let mut message = format!("{flavour} could not be asked what it knows of the services");
    if let Some(why) = why {
        message.push_str(&format!(": {why}"));
    }
    Check::warning(
        "manager",
        message,
        format!(
            "their state is not checked; `{} status` says why",
            flavour.program()
        ),
    )
}

/// The files of the units in place and as their files describe them, and each
/// service as its file wants it in the manager. A unit file missing, or
/// different, is an error; one that differs in the lines of rbm alone is a
/// warning, as `apply` would write it again without a question. The state is
/// looked at only where the file is right, as a wrong file is where `apply`
/// starts. With nothing to say, one line says so for all of them.
pub(super) fn units(units: &[Unit], on_disk: &[OnDisk], known: Option<&[UnitState]>) -> Vec<Check> {
    let mut checks = Vec::new();
    for (unit, disk) in units.iter().zip(on_disk) {
        let name = unit.unit.as_str();
        let file = match (disk.there, disk.as_described) {
            (false, _) => Some(Check::error(
                name,
                format!("{name} is not installed: its unit file is missing"),
                "run `rbm apply`",
            )),
            (true, false) => Some(Check::error(
                name,
                format!("{name} is not as its file describes it"),
                "run `rbm apply`",
            )),
            (true, true) if !disk.as_written => Some(Check::warning(
                name,
                format!("{name} differs from its file in the lines of rbm alone"),
                "run `rbm apply`, which writes it again without a question",
            )),
            (true, true) => None,
        };
        match file {
            Some(check) => {
                checks.push(check.looking_at(unit.unit_dir.join(&unit.unit).display().to_string()))
            }
            None => checks.extend(state(unit, known)),
        }
    }
    if checks.is_empty() && !units.is_empty() {
        let all = units.len();
        checks.push(
            Check::ok(
                "units",
                format!("{all} of {all} unit files in place and as their files describe them"),
            )
            .looking_at(
                units
                    .iter()
                    .map(|unit| unit.unit_dir.join(&unit.unit).display().to_string())
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
        );
    }
    checks
}

/// What the health checks of the services came to, in the order of the file:
/// a service that is unhealthy is an error that says why, one still starting
/// after a failed run a warning, and where every one is healthy a line says
/// so. One that is not running is left to its state: there is no health to
/// speak of. A service whose checks never ran is not spoken of either.
pub(super) fn health(looked: &[(&str, &Verdict)]) -> Vec<Check> {
    let mut checks = Vec::new();
    let mut healthy = 0;
    for &(unit, verdict) in looked {
        let logs = format!("see what it wrote with `rbm logs {}`", stem(unit));
        match verdict.state {
            State::Healthy => healthy += 1,
            State::Unhealthy => {
                if let Some(why) = verdict.unhealthy() {
                    checks.push(Check::error(
                        unit,
                        format!("{unit} is unhealthy: {why}"),
                        logs,
                    ));
                }
            }
            State::Starting => {
                if let Some(why) = verdict.said() {
                    checks.push(Check::warning(
                        unit,
                        format!("{unit} is starting: {why}"),
                        logs,
                    ));
                }
            }
        }
    }
    if checks.is_empty() && healthy > 0 {
        let message = match healthy {
            1 => "1 service with health checks is healthy".to_string(),
            many => format!("{many} services with health checks are healthy"),
        };
        checks.push(Check::ok("health", message));
    }
    checks
}

/// What the manager says of `unit` where it is not as its file wants it: a
/// service that starts on its own is active, and enabled for boot where the
/// file says so; one that starts only when named is left to whoever starts it.
fn state(unit: &Unit, known: Option<&[UnitState]>) -> Option<Check> {
    let known = known?;
    let Some(known) = known
        .iter()
        .find(|state| state.id == unit.unit)
        .filter(|state| state.load_state != "not-found")
    else {
        return Some(
            Check::error(
                "state",
                format!("{} is in place, but systemd knows nothing of it", unit.unit),
                "run `rbm apply`",
            )
            .looking_at("systemctl show"),
        );
    };
    let auto = unit.start == Policy::Auto;
    let mut wrong = Vec::new();
    if auto && known.active_state != "active" {
        wrong.push(how(&known.active_state, &known.sub_state));
    }
    if auto && unit.enable && known.unit_file_state != "enabled" {
        wrong.push("is not enabled on boot".to_string());
    }
    if wrong.is_empty() {
        return None;
    }
    // A service that exits again and again, or that has failed, is not
    // brought up by `apply`: its log says what is the matter with it.
    let quits =
        matches!(known.active_state.as_str(), "failed") || known.sub_state == "auto-restart";
    let help = if quits {
        format!("`rbm logs {}` says why", unit.name)
    } else if unit.stop == Policy::Manual {
        format!(
            "run `rbm start {}`: apply leaves a service with stop = \"manual\" as it is",
            unit.name
        )
    } else {
        "run `rbm apply`".to_string()
    };
    Some(
        Check::error(
            "state",
            format!("{} {}", unit.unit, wrong.join(" and ")),
            help,
        )
        .looking_at("systemctl show"),
    )
}

/// How a service is, in the words of the manager, as a line says it: one
/// that failed, one that keeps restarting, and the rest as they are.
fn how(active: &str, sub: &str) -> String {
    match (active, sub) {
        ("failed", _) => "has failed".to_string(),
        ("activating", "auto-restart") => "keeps restarting".to_string(),
        (active, _) => format!("is {active}"),
    }
}

/// Whether this user may read the journal of the machine, where the services
/// write: root and the group `systemd-journal` may, anyone else gets the
/// password asked for by `logs`. Joining the group spares it.
pub(super) fn journal(readable: Option<bool>, user: Option<&str>) -> Option<Check> {
    match (readable, user) {
        (Some(false), Some(user)) => Some(
            Check::warning(
                "journal",
                format!(
                    "the journal is root's here: `sudo usermod -aG systemd-journal {user}` spares the password"
                ),
                "run it as root, then open a new session",
            )
            .looking_at("/var/log/journal"),
        ),
        _ => None,
    }
}

/// The DDS variables of this shell against those of the services: a value set
/// on one side and not the other, or set differently, keeps a terminal from
/// seeing what the services publish. Unset on both sides is fine.
pub(super) fn variables(shell: &[(String, String)], units: &[Unit]) -> Vec<Check> {
    if units.is_empty() {
        return Vec::new();
    }
    let of = |values: &[(String, String)], name: &str| -> Option<String> {
        values
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    };
    let names = format!(
        "{}, {} and {}",
        DDS_VARIABLES[0], DDS_VARIABLES[1], DDS_VARIABLES[2]
    );
    let looked_at = format!("{names} of this shell and of the file");
    let mut checks = Vec::new();
    for name in DDS_VARIABLES {
        let mine = of(shell, name);
        let mut theirs: Vec<Option<String>> = Vec::new();
        for unit in units {
            let value = of(&unit.environment, name);
            if value != mine && !theirs.contains(&value) {
                theirs.push(value);
            }
        }
        if theirs.is_empty() {
            continue;
        }
        let theirs: Vec<String> = theirs
            .iter()
            .map(|value| value.clone().unwrap_or_else(|| "nothing".to_string()))
            .collect();
        let message = match mine {
            Some(mine) => {
                format!(
                    "this shell has {name}={mine}, the services get {}",
                    theirs.join(", ")
                )
            }
            None => format!(
                "this shell sets no {name}, the services get {}",
                theirs.join(", ")
            ),
        };
        checks.push(
            Check::warning("variables", message, "run `rbm set ros2`")
                .looking_at(looked_at.clone()),
        );
    }
    if checks.is_empty() {
        checks.push(Check::ok(
            "variables",
            format!("{names} agree between this shell and the services"),
        ));
        checks.last_mut().unwrap().looked_at = Some(looked_at);
    }
    checks
}
