//! `rbm doctor`: the health check in one command. It looks at the machine and
//! at the `rbm.toml` in reach, and says of each thing whether it is as it
//! should be, with what to do about it where it is not. Nothing is changed, no
//! root is asked for and no network is touched.
//!
//! The checks are in [`checks`], one function each, pure where a check can be:
//! they take what they look at, so that a test passes values. The machine is
//! read here, in one place. [`checking`] opens the report and [`report`]
//! prints what came out of the checks, in the look of Cargo, or as one JSON
//! document for a tool.

mod checks;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::cli::args::Options;
use crate::cli::error::{CliError, CliResult, EXIT_FAILURE};
use crate::cli::ros::colcon::sources;
use crate::cli::ros::commands::{manager, selected};
use crate::cli::ros::config::{Family, Flavour, Unit, Workspace};
use crate::cli::ros::deploy::systemd;
use crate::cli::ros::deploy::{self, Manager, UnitState, unit};
use crate::cli::ros::health::{self, Verdict};
use crate::cli::ros::inspect::distro::{Distro, ROS_ROOT};
use crate::cli::ros::inspect::introspect::{self, Package};
use crate::cli::shell::{Shell, StatusStyle};

use checks::{Check, Found, Status};

/// The columns the status word has inside its brackets, `warning` at most.
const WORD: usize = 7;
/// Where the message of a line starts, and what stands under one lines up.
const MESSAGE: usize = 15;
/// What ends one command of a line and starts another.
const SEPARATORS: [&str; 5] = ["&&", "||", ";", "|", "|&"];

pub(super) fn run(options: &Options, shell: &Shell, json: bool) -> CliResult<()> {
    let family = in_reach(options, shell)?;
    if !json {
        checking(
            shell,
            family.as_ref().map(|family| family.own.path.as_path()),
        );
    }
    let units = family
        .as_ref()
        .map(|family| deploy::units(&family.tree))
        .unwrap_or_default();
    let mut checks = vec![checks::init(
        pid_one().as_deref(),
        Flavour::machine(),
        stand_in(),
        systemd_version(shell).as_deref(),
    )];
    checks.push(checks::ros(
        &Distro::installed(Path::new(ROS_ROOT)),
        Distro::from_environment(Path::new(ROS_ROOT)),
        units.iter().map(|unit| unit.source_scripts.len()).sum(),
    ));
    match &family {
        Some(family) => file(&mut checks, family, &units, shell, options),
        None => checks.push(checks::no_file()),
    }
    checks.extend(checks::variables(&shell_variables(), &units));
    report(shell, &checks, json)
}

/// The line the report opens with, before anything is asked of the machine:
/// what is checked, the file in reach and the machine.
fn checking(shell: &Shell, file: Option<&Path>) {
    let subject = match file {
        Some(file) => format!("{} and this machine", file.display()),
        None => "this machine".to_string(),
    };
    shell.status("Checking", subject);
}

/// The file in reach with what it registers and what is above it, as every
/// command takes it; where there is none, the machine is checked alone.
fn in_reach(options: &Options, shell: &Shell) -> CliResult<Option<Family>> {
    let given = options.config.is_some() || options.user || options.global;
    let found = if given {
        Some(selected(options, shell)?)
    } else {
        std::env::current_dir()
            .ok()
            .and_then(|directory| Workspace::above(&directory).ok().flatten())
    };
    let Some(workspace) = found else {
        return Ok(None);
    };
    let mut family = if given {
        Family::alone(workspace)
    } else {
        Family::from(workspace)?
    };
    for note in &family.notes {
        shell.warning(note.clone());
    }
    family.notes.clear();
    Ok(Some(family))
}

/// What the file in reach asks of the machine, in the order of the report.
fn file(
    checks: &mut Vec<Check>,
    family: &Family,
    units: &[Unit],
    shell: &Shell,
    options: &Options,
) {
    checks.extend(checks::scripts(&missing_scripts(units)));
    checks.extend(built(&family.tree));
    checks.extend(checks::commands(&looked_up(units)));
    let flavour = family.flavour().unwrap_or_else(|_| family.own.flavour());
    let names = units
        .iter()
        .map(|unit| unit.unit.clone())
        .collect::<Vec<_>>();
    // The manager is asked what it knows of the units. Systemd is asked
    // strictly: where it cannot be, as without the bus, the states are left
    // out, and that is said. Under launchd a service that is not loaded is no
    // answer, which is what the states say already.
    let manager = manager(shell, options, family.unit_dirs(), flavour);
    let known = if flavour == Flavour::Systemd {
        match manager.show(&names) {
            Ok(known) => Some(known),
            Err(error) => {
                let why = error
                    .detail_text()
                    .or_else(|| Some(error.message()))
                    .map(|text| text.trim().lines().next().unwrap_or_default().to_string())
                    .filter(|why| !why.is_empty());
                checks.push(checks::unasked(flavour, why.as_deref()));
                None
            }
        }
    } else {
        manager.known(&names)
    };
    checks.extend(checks::units(
        units,
        &units.iter().map(on_disk).collect::<Vec<_>>(),
        known.as_deref(),
    ));
    let looked = looked(units, known.as_deref(), manager.as_ref());
    checks.extend(checks::health(
        &looked
            .iter()
            .map(|(unit, verdict)| (*unit, verdict))
            .collect::<Vec<_>>(),
    ));
    if flavour == Flavour::Systemd {
        checks.extend(checks::journal(journal_readable(), account().as_deref()));
    }
}

/// Where the checks of the services that have any stand, in the order of the
/// file: run where the manager could be asked, and not on a dry run, where
/// nothing is run.
fn looked<'a>(
    units: &'a [Unit],
    known: Option<&[UnitState]>,
    manager: &dyn Manager,
) -> Vec<(&'a str, Verdict)> {
    let Some(known) = known else {
        return Vec::new();
    };
    if manager.is_dry_run() || !units.iter().any(|unit| unit.health.is_some()) {
        return Vec::new();
    }
    let shown: Vec<&Unit> = units.iter().collect();
    let verdicts = health::look(&shown, known, manager, health::cache().as_deref());
    units
        .iter()
        .filter_map(|unit| Some((unit.unit.as_str(), verdicts.get(&unit.unit)?.clone())))
        .collect()
}

/// The scripts the file tells a service to source that are not there, once
/// each, in the order of the file.
fn missing_scripts(units: &[Unit]) -> Vec<PathBuf> {
    let mut missing = Vec::new();
    for unit in units {
        for script in &unit.source_scripts {
            if !script.is_file() && !missing.contains(script) {
                missing.push(script.clone());
            }
        }
    }
    missing
}

/// Each workspace of the tree that has packages in its sources is built.
fn built(tree: &[Workspace]) -> Vec<Check> {
    tree.iter()
        .enumerate()
        .filter_map(|(position, workspace)| {
            // The workspace itself, then each tree it registers by its directory.
            let name = if position == 0 {
                "the workspace".to_string()
            } else {
                workspace.directory.display().to_string()
            };
            checks::built(
                &name,
                &sources::packages(&workspace.directory),
                workspace.directory.join("install/setup.bash").is_file(),
            )
        })
        .collect()
}

/// The file of a unit: there, as its file describes it, and as rbm writes it.
fn on_disk(unit: &Unit) -> checks::OnDisk {
    let path = deploy::unit_file(unit);
    checks::OnDisk {
        there: path.is_file(),
        as_described: path.is_file() && unit::reads_the_same(&path, unit),
        as_written: deploy::unchanged(unit),
    }
}

/// What a command asks of the shell that sourced the scripts of its service.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Need {
    /// A program on the PATH.
    Program(String),
    /// A package that has to be installed, as the verb of `ros2` is one of
    /// its own: `ros2run`, `ros2launch`.
    Installed(String),
    /// The executable of a package, as `ros2 run PKG EXE` and `rosrun PKG EXE`
    /// name it.
    Executable { package: String, executable: String },
    /// A launch file of a package, as `ros2 launch PKG FILE` and `roslaunch
    /// PKG FILE` name it.
    Launch { package: String, file: String },
}

/// What `command` asks for, in the order of its words: the program of each
/// command of the line, and the package with the executable or the launch
/// file it names, in place of the program that runs it.
fn needs(command: &str) -> Vec<Need> {
    let Some(words) = shlex::split(command) else {
        return Vec::new();
    };
    let mut needs = Vec::new();
    let mut rest: &[String] = &words;
    loop {
        let start = rest
            .iter()
            .position(|word| !assignment(word))
            .unwrap_or(rest.len());
        rest = &rest[start..];
        let Some((program, after)) = rest.split_first() else {
            break;
        };
        let end = after
            .iter()
            .position(|word| SEPARATORS.contains(&word.as_str()))
            .unwrap_or(after.len());
        let (own, next) = after.split_at(end);
        needs.extend(need_of(program, own));
        rest = next.get(1..).unwrap_or_default();
    }
    needs
}

/// Whether a word is a `NAME=value` in front of a program.
fn assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|character: char| character.is_ascii_digit())
            && name
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '_')
    })
}

/// A package as colcon names it on its command line.
fn is_package(word: &str) -> bool {
    !word.is_empty()
        && word
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "_-".contains(character))
}

/// What one command of a line asks for, by its program and what follows it.
fn need_of(program: &str, own: &[String]) -> Vec<Need> {
    let name = Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(program);
    let package = |index: usize| own.get(index).filter(|word| is_package(word));
    let thing = |index: usize| own.get(index).cloned();
    match name {
        "rosrun" => match (package(0), thing(1)) {
            (Some(package), Some(executable)) => vec![Need::Executable {
                package: package.clone(),
                executable,
            }],
            _ => vec![Need::Program(name.to_string())],
        },
        "roslaunch" => match (package(0), thing(1)) {
            (Some(package), Some(file)) => vec![Need::Launch {
                package: package.clone(),
                file,
            }],
            _ => vec![Need::Program(name.to_string())],
        },
        "ros2" => match (own.first().map(String::as_str), package(1), thing(2)) {
            // Each verb of `ros2` is a package of its own, which a partial
            // installation may lack while `ros2` itself is there.
            (Some("run"), Some(package), Some(executable)) => vec![
                Need::Executable {
                    package: package.clone(),
                    executable,
                },
                Need::Installed("ros2run".to_string()),
            ],
            (Some("launch"), Some(package), Some(file)) => vec![
                Need::Launch {
                    package: package.clone(),
                    file,
                },
                Need::Installed("ros2launch".to_string()),
            ],
            _ => vec![Need::Program(name.to_string())],
        },
        _ => vec![Need::Program(name.to_string())],
    }
}

/// Whether the command of every service is found in a shell that sourced the
/// scripts of that service. The services are taken by their scripts, and each
/// list of scripts is sourced once for all of them; a service whose scripts
/// are not all there is not asked, which is an error of its own.
fn looked_up(units: &[Unit]) -> Vec<(String, Found)> {
    let mut groups: Vec<(Vec<PathBuf>, Vec<&Unit>)> = Vec::new();
    for unit in units {
        match groups
            .iter_mut()
            .find(|(scripts, _)| *scripts == unit.source_scripts)
        {
            Some((_, members)) => members.push(unit),
            None => groups.push((unit.source_scripts.clone(), vec![unit])),
        }
    }
    let mut looked = Vec::new();
    for (scripts, members) in groups {
        if !introspect::missing(&scripts).is_empty() {
            looked.extend(
                members
                    .iter()
                    .map(|unit| (unit.command.clone(), Found::NotAsked)),
            );
            continue;
        }
        let needs: Vec<Vec<Need>> = members.iter().map(|unit| needs(&unit.command)).collect();
        let programs: Vec<String> = needs
            .iter()
            .flatten()
            .filter_map(|need| match need {
                Need::Program(program) => Some(program.clone()),
                _ => None,
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let on_path = programs_on_path(&scripts, &programs);
        let packages = needs
            .iter()
            .flatten()
            .any(|need| !matches!(need, Need::Program(_)))
            .then(|| introspect::packages(&scripts).map_err(|error| error.message));
        for (unit, needs) in members.iter().zip(needs) {
            let missing = needs
                .iter()
                .find_map(|need| missing_of(need, &scripts, &packages, &on_path));
            looked.push((unit.command.clone(), missing.map_or(Found::Yes, Found::No)));
        }
    }
    looked
}

/// Which of `programs` the PATH has in a shell that sourced `scripts`, asked
/// all at once; `Err` says why the shell could not be had, as where a script
/// is there but fails to source.
fn programs_on_path(scripts: &[PathBuf], programs: &[String]) -> Result<BTreeSet<String>, String> {
    if programs.is_empty() {
        return Ok(BTreeSet::new());
    }
    const ASK: &str =
        "for p in \"$@\"; do command -v -- \"$p\" >/dev/null 2>&1 && printf '%s\\n' \"$p\"; done";
    let mut arguments: Vec<&str> = vec!["bash", "-c", ASK, "rbm"];
    arguments.extend(programs.iter().map(String::as_str));
    introspect::run(scripts, &arguments)
        .map(|said| said.lines().map(str::to_string).collect())
        .map_err(|error| sourcing_failed(&error, &arguments.join(" ")))
}

/// Why the shell that sources the scripts could not be had, in so many words:
/// what it said, or that it said nothing.
fn sourcing_failed(error: &introspect::LookError, asked: &str) -> String {
    let rest = error
        .message
        .strip_prefix(&format!("`{asked}`"))
        .unwrap_or(&error.message);
    format!("sourcing the scripts{}", rest.trim_end())
        .trim_end_matches(':')
        .to_string()
}

/// Why a need is not met after sourcing `scripts`; `None` where it is.
fn missing_of(
    need: &Need,
    scripts: &[PathBuf],
    packages: &Option<Result<Vec<Package>, String>>,
    on_path: &Result<BTreeSet<String>, String>,
) -> Option<String> {
    match need {
        Need::Program(program) => match on_path {
            Ok(on_path) => (!on_path.contains(program))
                .then(|| format!("no `{program}` on the PATH after sourcing")),
            Err(why) => Some(why.clone()),
        },
        Need::Installed(package) => named_package(packages, package).err(),
        Need::Executable {
            package,
            executable,
        } => {
            let found = match named_package(packages, package) {
                Ok(found) => found,
                Err(why) => return Some(why),
            };
            let executables = introspect::executables(scripts, &found).unwrap_or_default();
            (!executables.iter().any(|found| found == executable))
                .then(|| format!("`{executable}` is not an executable of `{package}`"))
        }
        Need::Launch { package, file } => {
            let found = match named_package(packages, package) {
                Ok(found) => found,
                Err(why) => return Some(why),
            };
            let all = found.launch_files();
            (!all.iter().any(|path| names(path, file)))
                .then(|| format!("`{file}` is not a launch file of `{package}`"))
        }
    }
}

/// The package a command names among what the scripts brought in; `Err` says
/// why there is none, where nothing could be looked for or it is not installed.
fn named_package(
    packages: &Option<Result<Vec<Package>, String>>,
    name: &str,
) -> Result<Package, String> {
    match packages {
        Some(Ok(packages)) => packages
            .iter()
            .find(|package| package.name == name)
            .cloned()
            .ok_or_else(|| format!("package `{name}` is not installed")),
        Some(Err(why)) => Err(why.clone()),
        None => Err(format!("package `{name}` is not installed")),
    }
}

/// Whether a launch file is the one a command names, as ROS takes it: by its
/// name, with the extension or without it.
fn names(path: &Path, file: &str) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    name == file
        || path.file_stem().and_then(|stem| stem.to_str()) == Some(file)
        || name == format!("{file}.launch")
}

/// The first process of the machine, by the name of its command.
fn pid_one() -> Option<String> {
    std::fs::read_to_string("/proc/1/comm")
        .ok()
        .map(|text| text.trim().to_string())
}

/// The version of systemd as `systemctl` says it: the number alone, as `255`
/// of `systemd 255 (255.4-1ubuntu8.19)`. Asked without root; `None` with a
/// stand-in, as in a test, or where there is no `systemctl`.
fn systemd_version(shell: &Shell) -> Option<String> {
    if stand_in() || Flavour::machine() == Flavour::Launchd {
        return None;
    }
    let output = std::process::Command::new(crate::cli::root::find("systemctl")?)
        .arg("--version")
        .output()
        .ok()?;
    if !output.status.success() {
        shell.verbose_warning("`systemctl --version` did not answer");
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("systemd "))
        .and_then(|rest| rest.split_whitespace().next())
        .filter(|version| !version.is_empty())
        .map(str::to_string)
}

/// Whether a stand-in for a manager is set, which means a test.
fn stand_in() -> bool {
    [Flavour::Systemd, Flavour::Launchd]
        .into_iter()
        .any(|flavour| std::env::var_os(flavour.stand_in()).is_some_and(|value| !value.is_empty()))
}

/// Whether this user may read the journal of the machine; asked of no one
/// where a stand-in for `journalctl` means a test.
fn journal_readable() -> Option<bool> {
    if std::env::var_os("RBM_JOURNALCTL").is_some_and(|value| !value.is_empty()) {
        return None;
    }
    systemd::system_journal_readable()
}

/// This user by name, for the group to join.
fn account() -> Option<String> {
    uzers::get_user_by_uid(uzers::get_effective_uid())
        .map(|user| user.name().to_string_lossy().into_owned())
}

/// The DDS variables of this shell, the three `rbm set ros2` writes.
fn shell_variables() -> Vec<(String, String)> {
    checks::DDS_VARIABLES
        .iter()
        .filter_map(|name| {
            std::env::var(name)
                .ok()
                .map(|value| (name.to_string(), value))
        })
        .collect()
}

/// The counts of the report, as the last line and `--json` say them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Summary {
    pub checks: usize,
    pub ok: usize,
    pub warnings: usize,
    pub errors: usize,
}

impl Summary {
    fn of(checks: &[Check]) -> Self {
        let mut summary = Self {
            checks: checks.len(),
            ok: 0,
            warnings: 0,
            errors: 0,
        };
        for check in checks {
            match check.status {
                Status::Ok => summary.ok += 1,
                Status::Warning => summary.warnings += 1,
                Status::Error => summary.errors += 1,
            }
        }
        summary
    }

    /// What the last line says, as `7 checks: 5 ok, 2 warnings, 1 error`.
    fn said(&self) -> String {
        format!(
            "{} checks: {} ok, {} warning{}, {} error{}",
            self.checks,
            self.ok,
            self.warnings,
            plural(self.warnings),
            self.errors,
            plural(self.errors)
        )
    }

    /// The color of the last line: that of the worst that came out.
    fn style(&self) -> StatusStyle {
        if self.errors > 0 {
            StatusStyle::Error
        } else if self.warnings > 0 {
            StatusStyle::Warning
        } else {
            StatusStyle::Success
        }
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

/// The whole report as `--json` writes it.
#[derive(Debug, Serialize)]
struct Document<'a> {
    summary: Summary,
    checks: Vec<checks::Shown<'a>>,
}

/// Print what the checks came to: in the look of Cargo, or as one document.
/// The exit code is 101 with any error, and 0 otherwise.
fn report(shell: &Shell, checks: &[Check], json: bool) -> CliResult<()> {
    let summary = Summary::of(checks);
    if json {
        shell.result_json(&Document {
            summary: summary.clone(),
            checks: checks.iter().map(Check::shown).collect(),
        });
    } else {
        let color = shell.result_color();
        for check in checks {
            shell.result(line(color, check));
            if shell.is_verbose()
                && let Some(looked_at) = &check.looked_at
            {
                shell.result(under(color.dim(&format!("looked at {looked_at}"))));
            }
            if let Some(help) = &check.help {
                shell.result(under(format!("help: {help}")));
            }
        }
        shell.result_status("Finished", summary.said(), summary.style());
    }
    if summary.errors == 0 {
        Ok(())
    } else {
        Err(CliError::reported(EXIT_FAILURE))
    }
}

/// The line of a check: the status word right-aligned in its brackets, in the
/// color of its status, then the message at the column of every line.
fn line(color: &crate::cli::color::ColorText, check: &Check) -> String {
    let word = check.status.word();
    let padded = format!("{}{word}", " ".repeat(WORD.saturating_sub(word.len())));
    let brackets = match check.status {
        Status::Ok => color.green_bold(&format!("[{padded}]")),
        Status::Warning => color.yellow_bold(&format!("[{padded}]")),
        Status::Error => color.red_bold(&format!("[{padded}]")),
    };
    format!(
        "{}{brackets} {}",
        " ".repeat(MESSAGE - WORD - 3),
        check.message
    )
}

/// What stands under a line, below its message.
fn under(text: impl std::fmt::Display) -> String {
    format!("{}{text}", " ".repeat(MESSAGE))
}
