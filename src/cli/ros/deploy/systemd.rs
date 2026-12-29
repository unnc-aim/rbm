//! Talking to systemd, through `systemctl` and `journalctl`.

use std::path::{Path, PathBuf};

use super::manager::{Manager, Runner, UnitState};
use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::config::Flavour;
use crate::cli::shell::Shell;

pub struct Systemd<'a> {
    runner: Runner<'a>,
    systemctl: PathBuf,
    journalctl: PathBuf,
}

const STATE_PROPERTIES: &str = "Id,LoadState,ActiveState,SubState,UnitFileState,Description";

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

    /// `journalctl` for the units on the user's terminal: the last `lines`
    /// entries, and then following when `follow` is set.
    fn logs(&self, services: &[(String, PathBuf)], lines: usize, follow: bool) -> CliResult<i32> {
        let names: Vec<String> = services.iter().map(|(unit, _)| unit.clone()).collect();
        if names.is_empty() {
            return Ok(0);
        }
        let lines = lines.to_string();
        let mut arguments = Vec::new();
        for unit in &names {
            arguments.push(format!("--unit={unit}"));
        }
        arguments.push("--lines".to_string());
        arguments.push(lines);
        arguments.push(if follow { "--follow" } else { "--no-pager" }.to_string());
        let arguments = arguments.iter().map(String::as_str).collect::<Vec<_>>();
        self.runner.attached(&self.journalctl, &arguments)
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

fn parse_states(text: &str) -> Vec<UnitState> {
    text.split("\n\n")
        .filter_map(|block| {
            let property = |name: &str| {
                block.lines().find_map(|line| {
                    let (key, value) = line.split_once('=')?;
                    (key == name).then(|| value.to_string())
                })
            };
            Some(UnitState {
                id: property("Id")?,
                load_state: property("LoadState")?,
                active_state: property("ActiveState")?,
                sub_state: property("SubState")?,
                unit_file_state: property("UnitFileState")?,
                description: property("Description")?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: &str = "Id=ssh.service\nDescription=OpenBSD Secure Shell server\nLoadState=loaded\nActiveState=active\nSubState=running\nUnitFileState=disabled\n\nId=nope.service\nDescription=nope.service\nLoadState=not-found\nActiveState=inactive\nSubState=dead\nUnitFileState=\n\n";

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
                },
                UnitState {
                    id: "nope.service".into(),
                    load_state: "not-found".into(),
                    active_state: "inactive".into(),
                    sub_state: "dead".into(),
                    unit_file_state: String::new(),
                    description: "nope.service".into(),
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
    fn the_state_of_every_unit_is_asked_in_one_call() {
        assert_eq!(
            [
                "show",
                "--no-pager",
                "--property=Id,LoadState,ActiveState,SubState,UnitFileState,Description",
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
