//! Talking to systemd, through `systemctl` and `journalctl`.

use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::Duration;

use super::manager::{Exit, Manager, Runner, UnitState};
use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::config::Flavour;
use crate::cli::shell::Shell;

pub struct Systemd<'a> {
    runner: Runner<'a>,
    systemctl: PathBuf,
    journalctl: PathBuf,
}

/// What `systemctl show` is asked of each unit, in one call: what it is and
/// how it is, how often systemd started it again, how long it has been up,
/// and how its last run ended.
const STATE_PROPERTIES: &str = "Id,LoadState,ActiveState,SubState,UnitFileState,Description,NRestarts,ActiveEnterTimestampMonotonic,Result,ExecMainCode,ExecMainStatus";

impl<'a> Systemd<'a> {
    /// Talk to the real `systemctl` and `journalctl`, or to the stand-ins
    /// that `RBM_SYSTEMCTL` and `RBM_JOURNALCTL` name. Where systemd is not
    /// running, every command stops before anything is asked of it.
    pub fn new(shell: &'a Shell, verbose: bool, dry_run: bool) -> Self {
        Self::detached(shell, verbose, dry_run)
            .stopped_by(|| (!running()).then(absent))
            .systemctl(Runner::program("RBM_SYSTEMCTL", "systemctl"))
            .journalctl(Runner::program("RBM_JOURNALCTL", "journalctl"))
    }

    /// The same runner without any command set, and stopped by nothing, for
    /// tests that bring their own.
    pub fn detached(shell: &'a Shell, verbose: bool, dry_run: bool) -> Self {
        Self {
            runner: Runner::new(shell, verbose, dry_run, NEEDS),
            systemctl: PathBuf::new(),
            journalctl: PathBuf::new(),
        }
    }

    /// Stop every command with the error `absent` gives, before anything is
    /// asked of systemd.
    fn stopped_by(mut self, absent: fn() -> Option<CliError>) -> Self {
        self.runner = self.runner.stopped_by(absent);
        self
    }

    pub fn systemctl(mut self, program: PathBuf) -> Self {
        self.systemctl = program;
        self
    }

    pub fn journalctl(mut self, program: PathBuf) -> Self {
        self.journalctl = program;
        self
    }

    /// `systemctl <verb> [options] -- <units>`: the separator keeps a unit
    /// name from ever being read as an option. Strictly, a failure fails the
    /// operation; else it is a line.
    fn act(&self, verb: &str, options: &[&str], units: &[String], strictly: bool) -> CliResult<()> {
        if units.is_empty() {
            return Ok(());
        }
        let mut arguments = vec![verb];
        arguments.extend_from_slice(options);
        arguments.push("--");
        arguments.extend(as_text(units));
        if strictly {
            self.runner.run(&self.systemctl, &arguments)?;
        } else {
            self.runner.leniently(&self.systemctl, &arguments);
        }
        Ok(())
    }
}

impl Manager for Systemd<'_> {
    fn flavour(&self) -> Flavour {
        Flavour::Systemd
    }

    fn is_dry_run(&self) -> bool {
        self.runner.is_dry_run()
    }

    fn reload(&self) -> CliResult<()> {
        self.runner.run(&self.systemctl, &["daemon-reload"])?;
        if !self.is_dry_run() {
            self.runner
                .shell()
                .status("Reloaded", "systemd configuration");
        }
        Ok(())
    }

    fn enable_now(&self, units: &[String]) -> CliResult<()> {
        self.act("enable", &["--now"], units, true)
    }

    fn enable(&self, units: &[String]) -> CliResult<()> {
        self.act("enable", &[], units, true)
    }

    /// Systemd has the one word for both: the unit is started, and whether it
    /// starts at boot is no business of that.
    fn start(&self, units: &[String]) -> CliResult<()> {
        self.act("start", &[], units, true)
    }

    fn start_only(&self, units: &[String]) -> CliResult<()> {
        self.start(units)
    }

    fn restart(&self, units: &[String]) -> CliResult<()> {
        self.act("restart", &[], units, true)
    }

    fn stop(&self, units: &[String]) -> CliResult<()> {
        self.act("stop", &[], units, true)
    }

    fn disable_now(&self, units: &[String]) {
        self.act("disable", &["--now"], units, false).ok();
    }

    /// Nothing is left behind of a unit systemd forgets with its file.
    fn take_down(&self, units: &[String]) {
        self.disable_now(units)
    }

    /// A unit file alone starts nothing at boot, not even under systemd.
    fn park(&self, _units: &[String]) -> CliResult<()> {
        Ok(())
    }

    fn forget_failures(&self) {
        self.runner.leniently(&self.systemctl, &["reset-failed"]);
    }

    fn known(&self, units: &[String]) -> Option<Vec<UnitState>> {
        if units.is_empty() || self.is_dry_run() {
            return None;
        }
        let arguments = show_arguments(units);
        let arguments = as_text(&arguments);
        let output = self.runner.ask(&self.systemctl, &arguments)?;
        output
            .status
            .success()
            .then(|| parse_states(&String::from_utf8_lossy(&output.stdout)))
    }

    fn show(&self, units: &[String]) -> CliResult<Vec<UnitState>> {
        if units.is_empty() {
            return Ok(Vec::new());
        }
        let arguments = show_arguments(units);
        let arguments = as_text(&arguments);
        let output = self.runner.run(&self.systemctl, &arguments)?;
        Ok(parse_states(&String::from_utf8_lossy(&output.stdout)))
    }

    fn status(&self, units: &[String], lines: usize) -> CliResult<i32> {
        if units.is_empty() {
            return Ok(0);
        }
        let lines = lines.to_string();
        let mut arguments = vec!["status", "--no-pager", "-l", "-n", &lines, "--"];
        arguments.extend(as_text(units));
        self.runner.attached(&self.systemctl, &arguments)
    }

    /// `journalctl` for the units, as JSON, which says of each entry when
    /// it was written, with what priority, and by which unit: the last
    /// `lines` entries, and then following when `follow` is set. One process
    /// for all of them, so each line says its own service.
    fn log_sources(
        &self,
        services: &[(String, PathBuf)],
        lines: usize,
        follow: bool,
    ) -> CliResult<Vec<(Child, Option<String>)>> {
        if services.is_empty() {
            return Ok(Vec::new());
        }
        let mut arguments: Vec<String> = services
            .iter()
            .map(|(unit, _)| format!("--unit={unit}"))
            .collect();
        arguments.extend([
            "--lines".to_string(),
            lines.to_string(),
            "--output=json".to_string(),
            "--no-pager".to_string(),
        ]);
        if follow {
            arguments.push("--follow".to_string());
        }
        let child = self.runner.started(&self.journalctl, &arguments)?;
        Ok(child.map(|child| vec![(child, None)]).unwrap_or_default())
    }

    fn reader(&self) -> Option<PathBuf> {
        Some(self.journalctl.clone())
    }
}

fn as_text(units: &[String]) -> Vec<&str> {
    units.iter().map(String::as_str).collect()
}

/// The arguments of `systemctl show` for `units`: every property rbm reads,
/// and the separator that keeps a unit name from being read as an option.
fn show_arguments(units: &[String]) -> Vec<String> {
    let mut arguments = vec![
        "show".to_string(),
        "--no-pager".to_string(),
        format!("--property={STATE_PROPERTIES}"),
        "--".to_string(),
    ];
    arguments.extend(units.iter().cloned());
    arguments
}

/// Why this machine may have no `systemctl`.
const NEEDS: &str = "rbm needs systemd to run services, which Linux has";

/// What to do where systemd is not running: the machine has it, as a
/// container and WSL do, only not as the first process.
const ABSENT: [&str; 2] = [
    "under WSL, turn it on with `rbm set wsl`, then restart WSL with `wsl --shutdown` in PowerShell",
    "in a container, start it with systemd as PID 1",
];

/// The error of a Linux where systemd is not the first process, as in a
/// container or in WSL before systemd is turned on: the fact, and what to do
/// about it, the same for every command.
pub fn absent() -> CliError {
    CliError::with_help(
        "systemd is not running on this machine, and rbm manages its services through it",
        ABSENT.join("\nhelp: "),
    )
}

/// Whether systemd is running on this machine: the first process is it. A
/// stand-in for one of its programs means a test, which runs as whoever starts
/// it, wherever that is.
pub fn running() -> bool {
    [Flavour::Systemd.stand_in(), "RBM_JOURNALCTL"]
        .iter()
        .any(|variable| std::env::var_os(variable).is_some_and(|value| !value.is_empty()))
        || std::fs::read_to_string("/proc/1/comm").is_ok_and(|comm| comm.trim() == "systemd")
}

/// Where journald keeps the journal of the machine: under either, a directory
/// per machine id with the files in it.
const JOURNAL_ROOTS: [&str; 2] = ["/var/log/journal", "/run/log/journal"];

/// Whether this user may read the journal of the machine, which is where the
/// services write. `Some(false)` where there is one and this user may not, as
/// journald lets the group `systemd-journal` read it and root; `None` where
/// there is none, as in a container: nothing for root to read either.
pub fn system_journal_readable() -> Option<bool> {
    let roots = JOURNAL_ROOTS.map(Path::new);
    journal_readable(&roots)
}

/// As [`system_journal_readable`], for the journals under `roots`: readable
/// when a file of the system's can be opened, the way `journalctl` opens the
/// files it may.
fn journal_readable(roots: &[&Path]) -> Option<bool> {
    let mut found = false;
    for root in roots {
        let Ok(machines) = std::fs::read_dir(root) else {
            // A directory there that may not be looked into holds one.
            found |= std::fs::symlink_metadata(root).is_ok_and(|meta| meta.is_dir());
            continue;
        };
        for machine in machines.flatten() {
            let Ok(files) = std::fs::read_dir(machine.path()) else {
                found = true;
                continue;
            };
            for file in files.flatten() {
                if !is_system_journal(&file.path()) {
                    continue;
                }
                found = true;
                if std::fs::File::open(file.path()).is_ok() {
                    return Some(true);
                }
            }
        }
    }
    found.then_some(false)
}

/// Whether `path` is a journal file of the system's, `system.journal` or one
/// archived as `system@….journal`, and not a user's own.
fn is_system_journal(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name.starts_with("system")
                && (name.ends_with(".journal") || name.ends_with(".journal~"))
        })
}

/// What a block of `systemctl show` says, a `Key=value` line each.
struct Report<'a>(&'a str);

impl<'a> Report<'a> {
    /// The value of the property `name`, as systemd wrote it.
    fn value(&self, name: &str) -> Option<&'a str> {
        self.0.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key == name).then_some(value)
        })
    }

    /// The value of the property `name` as a number; `None` where systemd
    /// says nothing of it, which is not a zero.
    fn number(&self, name: &str) -> Option<u64> {
        self.value(name)?.trim().parse().ok()
    }
}

/// How long each unit has been active, from what systemd says of the moment
/// it became so: the monotonic clock of this machine, in microseconds, which
/// is zero where the unit is not active.
fn active_for(entered: Option<u64>) -> Option<Duration> {
    let entered = entered.filter(|entered| *entered > 0)?;
    Some(Duration::from_micros(
        monotonic_micros().saturating_sub(entered),
    ))
}

/// The monotonic clock of this machine, in microseconds: the clock systemd
/// dates its timestamps by, which starts over at boot and never stands still.
fn monotonic_micros() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime writes into `now` and nothing else; the clock is
    // one every Unix has.
    unsafe {
        libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now);
    }
    u64::try_from(now.tv_sec).unwrap_or(0) * 1_000_000
        + u64::try_from(now.tv_nsec / 1_000).unwrap_or(0)
}

/// How the main process ended, from `ExecMainCode` with `ExecMainStatus`:
/// `0` it never ran or ended well, `1` it exited with the status, and from `2`
/// a signal ended it, whose number stands in place of a status.
fn exit(report: &Report<'_>) -> Option<Exit> {
    let status = report.number("ExecMainStatus")?;
    match report.number("ExecMainCode")? {
        0 => None,
        1 => i32::try_from(status).ok().map(Exit::Status),
        _ => Some(Exit::Signal(status.to_string())),
    }
}

fn parse_states(text: &str) -> Vec<UnitState> {
    text.split("\n\n")
        .filter_map(|block| {
            let report = Report(block);
            let property = |name: &str| report.value(name).map(str::to_string);
            let active_state = property("ActiveState")?;
            Some(UnitState {
                id: property("Id")?,
                load_state: property("LoadState")?,
                // A unit in a restart loop dates its last short start, which
                // is not how long it is up.
                active_for: (active_state == "active")
                    .then(|| active_for(report.number("ActiveEnterTimestampMonotonic")))
                    .flatten(),
                active_state,
                sub_state: property("SubState")?,
                unit_file_state: property("UnitFileState")?,
                description: property("Description")?,
                restarts: report
                    .number("NRestarts")
                    .and_then(|count| u32::try_from(count).ok()),
                result: property("Result").filter(|result| !result.is_empty()),
                exit: exit(&report),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What systemd printed of two units in a container, in its own order
    /// rather than that of the request.
    const REPORT: &str = "Result=success\nNRestarts=0\nExecMainCode=0\nExecMainStatus=0\nId=ssh.service\nDescription=OpenBSD Secure Shell server\nLoadState=loaded\nActiveState=active\nSubState=running\nUnitFileState=disabled\nActiveEnterTimestampMonotonic=0\n\nResult=success\nNRestarts=0\nExecMainCode=0\nExecMainStatus=0\nId=nope.service\nDescription=nope.service\nLoadState=not-found\nActiveState=inactive\nSubState=dead\nUnitFileState=\nActiveEnterTimestampMonotonic=0\n\n";

    /// What systemd says of one unit, each line a property.
    fn one(properties: &[&str]) -> UnitState {
        let mut states = parse_states(&format!("{}\n\n", properties.join("\n")));
        assert_eq!(1, states.len(), "{}", properties.join("\n"));
        states.remove(0)
    }

    #[test]
    fn each_unit_becomes_one_state() {
        let states = parse_states(REPORT);
        assert_eq!(
            vec![
                UnitState {
                    id: "ssh.service".into(),
                    load_state: "loaded".into(),
                    active_state: "active".into(),
                    sub_state: "running".into(),
                    unit_file_state: "disabled".into(),
                    description: "OpenBSD Secure Shell server".into(),
                    restarts: Some(0),
                    active_for: None,
                    result: Some("success".into()),
                    exit: None,
                },
                UnitState {
                    id: "nope.service".into(),
                    load_state: "not-found".into(),
                    active_state: "inactive".into(),
                    sub_state: "dead".into(),
                    unit_file_state: String::new(),
                    description: "nope.service".into(),
                    restarts: Some(0),
                    active_for: None,
                    result: Some("success".into()),
                    exit: None,
                },
            ],
            states
        );
        assert!(parse_states("").is_empty());
    }

    #[test]
    fn where_systemd_is_absent_one_error_says_what_to_do() {
        use crate::cli::test_support::text_shell;

        let (shell, human) = text_shell();
        absent().render(&shell);
        assert_eq!(
            concat!(
                "error: systemd is not running on this machine, and rbm manages its services through it\n",
                "\n",
                "help: under WSL, turn it on with `rbm set wsl`, then restart WSL with `wsl --shutdown` in PowerShell\n",
                "help: in a container, start it with systemd as PID 1\n",
            ),
            human.text()
        );
    }

    #[test]
    fn a_crash_loop_is_told_by_its_sub_state_its_count_and_its_status() {
        let state = one(&[
            "Result=exit-code",
            "NRestarts=310",
            "ExecMainCode=1",
            "ExecMainStatus=3",
            "Id=crasher.service",
            "Description=crasher.service",
            "LoadState=loaded",
            "ActiveState=activating",
            "SubState=auto-restart",
            "UnitFileState=static",
            "ActiveEnterTimestampMonotonic=1974766060508",
        ]);
        assert_eq!(Some(310), state.restarts);
        assert_eq!(Some("exit-code"), state.result.as_deref());
        assert_eq!(None, state.active_for, "it is not up");

        let exit = state.exit.expect("it ended badly");
        assert_eq!(Exit::Status(3), exit);
        assert_eq!("exit status 3", exit.short());
    }

    #[test]
    fn a_signal_is_told_apart_from_an_exit_status() {
        let state = one(&[
            "Result=signal",
            "NRestarts=0",
            "ExecMainCode=2",
            "ExecMainStatus=9",
            "Id=killed.service",
            "Description=killed.service",
            "LoadState=loaded",
            "ActiveState=failed",
            "SubState=failed",
            "UnitFileState=static",
            "ActiveEnterTimestampMonotonic=1973758957566",
        ]);
        assert_eq!(Some(0), state.restarts, "a count of zero is a zero");
        assert_eq!(Some(Exit::Signal("9".into())), state.exit);

        let exit = state.exit.expect("it ended badly");
        assert_eq!("signal 9", exit.short());
    }

    #[test]
    fn an_active_unit_is_up_since_the_monotonic_clock() {
        let entered = monotonic_micros().saturating_sub(5_000_000);
        let state = one(&[
            "Id=talker.service",
            "LoadState=loaded",
            "ActiveState=active",
            "SubState=running",
            "UnitFileState=enabled",
            "Description=talker.service",
            "Result=success",
            "NRestarts=2",
            "ExecMainCode=1",
            "ExecMainStatus=1",
            &format!("ActiveEnterTimestampMonotonic={entered}"),
        ]);
        let up = state.active_for.expect("it is active");
        assert!(
            Duration::from_secs(5) <= up && up < Duration::from_secs(6),
            "{up:?}"
        );
        assert_eq!(Some(2), state.restarts);
        assert_eq!(
            Some(Exit::Status(1)),
            state.exit,
            "what the run before ended in stays while this one runs"
        );
    }

    #[test]
    fn what_systemd_does_not_say_is_nothing_and_never_a_zero() {
        // The properties rbm used to ask for alone, as a stand-in says them.
        let state = one(&[
            "Id=a.service",
            "LoadState=loaded",
            "ActiveState=active",
            "SubState=running",
            "UnitFileState=enabled",
            "Description=A",
        ]);
        assert_eq!(None, state.restarts);
        assert_eq!(None, state.active_for);
        assert_eq!(None, state.result);
        assert_eq!(None, state.exit);
    }

    #[test]
    fn the_state_of_every_unit_is_asked_in_one_call() {
        assert_eq!(
            [
                "show",
                "--no-pager",
                "--property=Id,LoadState,ActiveState,SubState,UnitFileState,Description,NRestarts,ActiveEnterTimestampMonotonic,Result,ExecMainCode,ExecMainStatus",
                "--",
                "a.service",
                "b.service"
            ]
            .map(String::from)
            .to_vec(),
            show_arguments(&["a.service".to_string(), "b.service".to_string()])
        );
    }

    #[test]
    fn the_journal_of_the_system_is_readable_when_one_of_its_files_can_be_opened() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::TempDir::new().unwrap();
        let elsewhere = temp.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        let roots = [temp.path(), elsewhere.as_path()];
        let machine = temp.path().join("0123456789abcdef0123456789abcdef");

        // No journal at all: nothing for root to read either.
        assert_eq!(None, journal_readable(&roots));
        std::fs::create_dir(&machine).unwrap();
        assert_eq!(None, journal_readable(&roots), "a directory alone");

        // A user's own journal is not the system's.
        std::fs::write(machine.join("user-1000.journal"), "").unwrap();
        assert_eq!(None, journal_readable(&roots));

        let system = machine.join("system.journal");
        std::fs::write(&system, "").unwrap();
        assert_eq!(Some(true), journal_readable(&roots));

        if uzers::get_effective_uid() != 0 {
            std::fs::set_permissions(&system, std::fs::Permissions::from_mode(0o000)).unwrap();
            assert_eq!(
                Some(false),
                journal_readable(&roots),
                "there, and not to be read"
            );

            // An archived one counts, and a directory that may not be looked
            // into holds one.
            std::fs::remove_file(&system).unwrap();
            let archived = machine.join("system@1-2.journal~");
            std::fs::write(&archived, "").unwrap();
            assert_eq!(Some(true), journal_readable(&roots));
            std::fs::remove_file(&archived).unwrap();
            std::fs::set_permissions(&machine, std::fs::Permissions::from_mode(0o000)).unwrap();
            assert_eq!(Some(false), journal_readable(&roots));
            std::fs::set_permissions(&machine, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
}
