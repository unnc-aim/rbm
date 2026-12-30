//! Talking to the service manager, systemd through `systemctl` and launchd
//! through `launchctl`: what the two have in common for the operations, and
//! the running of their programs.
//!
//! Every command goes through the [`Runner`], so that `--dry-run` can list
//! what would run instead of running it, and `--verbose` can show each
//! command as it runs, the way Cargo shows what it executes.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output};

use serde::Serialize;

use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::config::Flavour;
use crate::cli::shell::Shell;

/// How the main process of a unit ended, where it did: by an exit status, or
/// by a signal. As `--json` writes it, `{"status": 3}` or `{"signal": "9"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Exit {
    /// It exited with this status.
    Status(i32),
    /// A signal ended it: its number, as systemd counts it, or the word
    /// launchd names it by.
    Signal(String),
}

impl Exit {
    /// In a sentence, as `systemctl status` says it: `exited with status 3`,
    /// `killed by signal 9`.
    pub fn said(&self) -> String {
        match self {
            Self::Status(status) => format!("exited with status {status}"),
            Self::Signal(signal) => format!("killed by signal {signal}"),
        }
    }

    /// For the narrow room of a column: `exit status 3`, `signal 9`.
    pub fn short(&self) -> String {
        match self {
            Self::Status(status) => format!("exit status {status}"),
            Self::Signal(signal) => format!("signal {signal}"),
        }
    }
}

/// What a manager reports for one unit. The words are those of systemd, which
/// the operations are written in; launchd's are put in their terms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitState {
    pub id: String,
    /// `loaded` where the manager has the unit, or its file is in place, and
    /// `not-found` where neither.
    pub load_state: String,
    /// `active`, `inactive`, `activating` or `failed`.
    pub active_state: String,
    /// `auto-restart` while the manager waits to start a failed service again.
    pub sub_state: String,
    /// `enabled` where the unit starts at boot, `disabled` where it does not,
    /// and nothing where the manager has no unit.
    pub unit_file_state: String,
    pub description: String,
    /// How many times the manager started the service again after a failure;
    /// `None` where it keeps no count, or has no unit.
    pub restarts: Option<u32>,
    /// How long the service has been active; `None` where it is not.
    pub active_for: Option<std::time::Duration>,
    /// What the last run ended in, as the manager says: `success`,
    /// `exit-code`, `signal` or another word of systemd's; `None` where it
    /// says nothing.
    pub result: Option<String>,
    /// How the main process of the last run ended; `None` where it has not
    /// run, ended well, or the manager does not say.
    pub exit: Option<Exit>,
}

/// What the service managers have in common, as the operations spell out what
/// they want done rather than a command of either.
pub trait Manager {
    fn flavour(&self) -> Flavour;

    /// Whether a dry run is in progress: nothing is executed, only listed.
    fn is_dry_run(&self) -> bool;

    /// Make the manager read the files again, once they were written.
    fn reload(&self) -> CliResult<()>;

    /// Enable for boot and start now, as `apply` does.
    fn enable_now(&self, units: &[String]) -> CliResult<()>;

    /// Enable for boot, and leave the service as it is.
    fn enable(&self, units: &[String]) -> CliResult<()>;

    /// Start a service, and leave its boot as it is.
    fn start(&self, units: &[String]) -> CliResult<()>;

    /// Start a service, and keep it from the boot: `enable = false`.
    fn start_only(&self, units: &[String]) -> CliResult<()>;

    /// Stop a service and start it again, from its file.
    fn restart(&self, units: &[String]) -> CliResult<()>;

    /// Stop a service.
    fn stop(&self, units: &[String]) -> CliResult<()>;

    /// Stop a service, and keep it from the boot.
    fn disable_now(&self, units: &[String]);

    /// Stop a service for good, as its file is about to go, and leave nothing
    /// behind of it in the manager.
    fn take_down(&self, units: &[String]);

    /// Leave a service to `rbm apply`: in place, but not at the next boot
    /// until that enables it.
    fn park(&self, units: &[String]) -> CliResult<()>;

    /// Forget the failures of the services that were taken down.
    fn forget_failures(&self);

    /// What the manager knows of each unit right now, asked on the side
    /// before anything is changed, to find the units that are as a command
    /// wants them already. `None` where there is nothing to go by, as on a
    /// dry run, where nothing is run, or where the manager cannot be asked:
    /// what follows then runs as it would have.
    fn known(&self, units: &[String]) -> Option<Vec<UnitState>>;

    /// The same, and an error where the manager cannot be asked. How long a
    /// unit has been active is told from the moment of the call.
    fn show(&self, units: &[String]) -> CliResult<Vec<UnitState>>;

    /// `units` in two: those that are not as `settled` wants them, which are
    /// a command's work, and those that are already. What the manager told
    /// nothing of is work too, as where nothing could be asked at all.
    fn split(
        &self,
        units: &[String],
        settled: fn(&UnitState) -> bool,
    ) -> (Vec<String>, Vec<String>) {
        let known = self.known(units).unwrap_or_default();
        units.iter().cloned().partition(|unit| {
            !known
                .iter()
                .any(|state| &state.id == unit && settled(state))
        })
    }

    /// The full status of the units on the user's terminal, with `lines` log
    /// lines; its exit code is passed on.
    fn status(&self, units: &[String], lines: usize) -> CliResult<i32>;

    /// The logs of the services as they come: a process started for each
    /// source, with the unit its lines are of where one process is one
    /// service, and `None` where each line says its own, as the journal
    /// does. The last `lines` entries, and following when `follow` is set.
    /// On a dry run nothing is started, and the commands are listed.
    fn log_sources(
        &self,
        services: &[(String, PathBuf)],
        lines: usize,
        follow: bool,
    ) -> CliResult<Vec<(Child, Option<String>)>>;

    /// What identifies the run of `unit` where the manager cannot date its
    /// start: the process launchd started. `None` where the manager dates it,
    /// as systemd does by how long the unit has been active.
    fn process(&self, unit: &str) -> CliResult<Option<String>> {
        let _ = unit;
        Ok(None)
    }

    /// The program the log of the services is read through, where there is
    /// one: `journalctl` under systemd. launchd has the services write files.
    fn reader(&self) -> Option<PathBuf> {
        None
    }
}

/// Running the programs of a manager.
pub(super) struct Runner<'a> {
    shell: &'a Shell,
    verbose: bool,
    dry_run: bool,
    /// What rbm needs when the program is not on this machine.
    needs: &'static str,
    /// The error that stops every command where the manager itself does not
    /// run, as systemd does not in a container: `None` where nothing does.
    absent: Option<fn() -> Option<CliError>>,
}

impl<'a> Runner<'a> {
    pub fn new(shell: &'a Shell, verbose: bool, dry_run: bool, needs: &'static str) -> Self {
        Self {
            shell,
            verbose,
            dry_run,
            needs,
            absent: None,
        }
    }

    /// Stop every command with the error `absent` gives while the manager does
    /// not run here, before anything is asked of it.
    pub fn stopped_by(mut self, absent: fn() -> Option<CliError>) -> Self {
        self.absent = Some(absent);
        self
    }

    /// The error of a manager that does not run here, when there is one. A dry
    /// run runs nothing, so it is stopped by nothing.
    fn stopped(&self) -> Option<CliError> {
        (!self.dry_run)
            .then(|| self.absent.and_then(|absent| absent()))
            .flatten()
    }

    pub fn is_dry_run(&self) -> bool {
        self.dry_run
    }

    /// The terminal the commands of the manager report on.
    pub fn shell(&self) -> &Shell {
        self.shell
    }

    /// The program a variable names, or the one on the `PATH`.
    pub fn program(variable: &str, default: &str) -> PathBuf {
        std::env::var_os(variable)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(default))
    }

    /// Run a command and fail the operation when it fails.
    pub fn run(&self, program: &Path, arguments: &[&str]) -> CliResult<Output> {
        if let Some(error) = self.stopped() {
            return Err(error);
        }
        self.announce(program, arguments);
        if self.dry_run {
            return Ok(empty_output());
        }
        let output = Command::new(program)
            .args(arguments.iter().map(OsStr::new))
            .output()
            .map_err(|error| self.could_not_run(program, &error))?;
        if output.status.success() {
            return Ok(output);
        }
        Err(self.refused(program, arguments, &output))
    }

    /// Run a command whose failure is only worth a line, such as stopping a
    /// unit that was never started.
    pub fn leniently(&self, program: &Path, arguments: &[&str]) -> Output {
        if let Some(error) = self.stopped() {
            self.shell.warning(error.message());
            return empty_output();
        }
        self.announce(program, arguments);
        if self.dry_run {
            return empty_output();
        }
        match Command::new(program)
            .args(arguments.iter().map(OsStr::new))
            .output()
        {
            Ok(output) if output.status.success() => output,
            Ok(output) => {
                let error = self.refused(program, arguments, &output);
                self.shell.warning(error.message());
                if let Some(details) = error.detail_text() {
                    self.shell.diagnostic(details);
                }
                output
            }
            Err(error) => {
                self.shell
                    .warning(format!("could not run {}: {error}", program.display()));
                empty_output()
            }
        }
    }

    /// Start a command and leave its output to the caller, who reads it as
    /// it comes: the logs, line by line. `None` on a dry run, where nothing
    /// is started and the command is only listed.
    pub(super) fn started(&self, program: &Path, arguments: &[String]) -> CliResult<Option<Child>> {
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
        self.announce(program, &arguments);
        if self.dry_run {
            return Ok(None);
        }
        Command::new(program)
            .args(&arguments)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map(Some)
            .map_err(|error| self.could_not_run(program, &error))
    }

    /// Run a command on the user's terminal, for the full status; its exit
    /// code is passed on.
    pub fn attached(&self, program: &Path, arguments: &[&str]) -> CliResult<i32> {
        if let Some(error) = self.stopped() {
            return Err(error);
        }
        self.announce(program, arguments);
        if self.dry_run {
            return Ok(0);
        }
        let status = Command::new(program)
            .args(arguments.iter().map(OsStr::new))
            .status()
            .map_err(|error| self.could_not_run(program, &error))?;
        Ok(status.code().unwrap_or(1))
    }

    /// Ask a command and take its answer as it comes: what it said is for the
    /// caller to read. Nothing is executed on a dry run, and the operation
    /// fails only where the program cannot be run at all.
    pub fn asked(&self, program: &Path, arguments: &[&str]) -> CliResult<Output> {
        if let Some(error) = self.stopped() {
            return Err(error);
        }
        self.announce(program, arguments);
        if self.dry_run {
            return Ok(empty_output());
        }
        Command::new(program)
            .args(arguments.iter().map(OsStr::new))
            .output()
            .map_err(|error| self.could_not_run(program, &error))
    }

    /// [`Runner::asked`], with a program that cannot be run as no answer.
    pub fn ask(&self, program: &Path, arguments: &[&str]) -> Option<Output> {
        self.asked(program, arguments).ok()
    }

    fn announce(&self, program: &Path, arguments: &[&str]) {
        let line = command_line(program, arguments);
        if self.dry_run {
            self.shell.status("Planned", format!("`{line}`"));
        } else if self.verbose {
            self.shell.verbose_status("Running", format!("`{line}`"));
        }
    }

    /// The error of a command that ran and failed: its line, and what it
    /// wrote to stderr.
    pub fn refused(&self, program: &Path, arguments: &[&str], output: &Output) -> CliError {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let code = output
            .status
            .code()
            .map_or_else(|| "a signal".to_string(), |code| format!("status {code}"));
        let failure = format!("`{}` exited with {code}", command_line(program, arguments));
        if stderr.is_empty() {
            CliError::failure(failure)
        } else {
            CliError::with_details(failure, stderr)
        }
    }

    /// Why a program of the manager's could not be run. A machine without
    /// that manager simply has none to run.
    fn could_not_run(&self, program: &Path, error: &std::io::Error) -> CliError {
        if error.kind() == std::io::ErrorKind::NotFound {
            return CliError::with_help(
                format!("{} is not on this machine", program.display()),
                self.needs.to_string(),
            );
        }
        CliError::failure(format!("could not run {}: {error}", program.display()))
    }
}

fn empty_output() -> Output {
    Output {
        status: std::process::ExitStatus::default(),
        stdout: Vec::new(),
        stderr: Vec::new(),
    }
}

/// A command with its arguments, quoted the way it could be typed again.
pub fn command_line(program: &Path, arguments: &[&str]) -> String {
    let mut line = program.display().to_string();
    for argument in arguments {
        let quoted = shlex::try_quote(argument).unwrap_or_else(|_| argument.to_string().into());
        line.push(' ');
        line.push_str(&quoted);
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_line_is_quoted_the_way_it_could_be_typed_again() {
        assert_eq!(
            "systemctl show -- a.service",
            command_line(Path::new("systemctl"), &["show", "--", "a.service"])
        );
        assert_eq!(
            "bash -c 'echo \"a b\"'",
            command_line(Path::new("bash"), &["-c", "echo \"a b\""])
        );
    }
}
