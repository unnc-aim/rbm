//! Talking to systemd, through `systemctl` and `journalctl`.
//!
//! Every command goes through here, so that `--dry-run` can list what would
//! run instead of running it, and `--verbose` can show each command as it
//! runs, the way Cargo shows what it executes.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::cli::error::{CliError, CliResult};
use crate::cli::shell::Shell;

pub struct Systemd<'a> {
    shell: &'a Shell,
    verbose: bool,
    dry_run: bool,
    systemctl: PathBuf,
    journalctl: PathBuf,
}

/// What systemd reports for one unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitState {
    pub id: String,
    pub load_state: String,
    pub active_state: String,
    pub sub_state: String,
    pub unit_file_state: String,
    pub description: String,
}

const STATE_PROPERTIES: &str = "Id,LoadState,ActiveState,SubState,UnitFileState,Description";

impl<'a> Systemd<'a> {
    /// Talk to the real `systemctl` and `journalctl`, or to the stand-ins
    /// that `RBM_SYSTEMCTL` and `RBM_JOURNALCTL` name.
    pub fn new(shell: &'a Shell, verbose: bool, dry_run: bool) -> Self {
        Self::detached(shell, verbose, dry_run)
            .systemctl(Self::program("RBM_SYSTEMCTL", "systemctl"))
            .journalctl(Self::program("RBM_JOURNALCTL", "journalctl"))
    }

    /// The same runner without any command set, for tests that bring their own.
    pub fn detached(shell: &'a Shell, verbose: bool, dry_run: bool) -> Self {
        Self {
            shell,
            verbose,
            dry_run,
            systemctl: PathBuf::new(),
            journalctl: PathBuf::new(),
        }
    }

    pub fn systemctl(mut self, program: PathBuf) -> Self {
        self.systemctl = program;
        self
    }

    pub fn journalctl(mut self, program: PathBuf) -> Self {
        self.journalctl = program;
        self
    }

    /// Whether a dry run is in progress: nothing is executed, only listed.
    pub fn is_dry_run(&self) -> bool {
        self.dry_run
    }

    /// The command that stands in for `systemctl`.
    pub fn systemctl_path(&self) -> PathBuf {
        self.systemctl.clone()
    }

    fn program(variable: &str, default: &str) -> PathBuf {
        std::env::var_os(variable)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(default))
    }

    /// Run a command and fail the operation when it fails.
    pub fn run(&self, program: &Path, arguments: &[&str]) -> CliResult<Output> {
        self.announce(program, arguments);
        if self.dry_run {
            return Ok(empty_output());
        }
        let output = Command::new(program)
            .args(arguments.iter().map(OsStr::new))
            .output()
            .map_err(|error| could_not_run(program, &error))?;
        if output.status.success() {
            return Ok(output);
        }
        Err(self.failed(program, arguments, &output))
    }

    /// Run a command whose failure is only worth a line, such as stopping a
    /// unit that was never started.
    pub fn run_leniently(&self, program: &Path, arguments: &[&str]) -> Output {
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
                let error = self.failed(program, arguments, &output);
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

    /// Run a command on the user's terminal, for logs and full status; its
    /// exit code is passed on.
    pub fn attached(&self, program: &Path, arguments: &[&str]) -> CliResult<i32> {
        self.announce(program, arguments);
        if self.dry_run {
            return Ok(0);
        }
        let status = Command::new(program)
            .args(arguments.iter().map(OsStr::new))
            .status()
            .map_err(|error| could_not_run(program, &error))?;
        Ok(status.code().unwrap_or(1))
    }

    fn announce(&self, program: &Path, arguments: &[&str]) {
        let line = command_line(program, arguments);
        if self.dry_run {
            self.shell.status("Planned", format!("`{line}`"));
        } else if self.verbose {
            self.shell.verbose_status("Running", format!("`{line}`"));
        }
    }

    fn failed(&self, program: &Path, arguments: &[&str], output: &Output) -> CliError {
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

    /// `systemctl <verb> [options] -- <units>`: the separator keeps a unit
    /// name from ever being read as an option.
    fn act(&self, verb: &str, options: &[&str], units: &[String]) -> CliResult<()> {
        if units.is_empty() {
            return Ok(());
        }
        let mut arguments = vec![verb];
        arguments.extend_from_slice(options);
        arguments.push("--");
        arguments.extend(as_text(units));
        self.run(&self.systemctl, &arguments)?;
        Ok(())
    }

    pub fn daemon_reload(&self) -> CliResult<()> {
        self.run(&self.systemctl, &["daemon-reload"])?;
        if !self.dry_run {
            self.shell.status("Reloaded", "systemd configuration");
        }
        Ok(())
    }

    pub fn enable(&self, units: &[String]) -> CliResult<()> {
        self.act("enable", &[], units)
    }

    /// Enable for boot and start now, as `apply` does.
    pub fn enable_now(&self, units: &[String]) -> CliResult<()> {
        self.act("enable", &["--now"], units)
    }

    pub fn start(&self, units: &[String]) -> CliResult<()> {
        self.act("start", &[], units)
    }

    pub fn stop(&self, units: &[String]) -> CliResult<()> {
        self.act("stop", &[], units)
    }

    pub fn restart(&self, units: &[String]) -> CliResult<()> {
        self.act("restart", &[], units)
    }

    /// Disable and stop; units that are not loaded are fine.
    pub fn disable_now(&self, units: &[String]) {
        if units.is_empty() {
            return;
        }
        let mut arguments = vec!["disable", "--now", "--"];
        arguments.extend(as_text(units));
        self.run_leniently(&self.systemctl, &arguments);
    }

    pub fn reset_failed(&self) {
        self.run_leniently(&self.systemctl, &["reset-failed"]);
    }

    /// What systemd knows about each unit right now.
    pub fn show(&self, units: &[String]) -> CliResult<Vec<UnitState>> {
        if units.is_empty() {
            return Ok(Vec::new());
        }
        let properties = format!("--property={STATE_PROPERTIES}");
        let mut arguments = vec!["show", "--no-pager", &properties, "--"];
        arguments.extend(as_text(units));
        let output = self.run(&self.systemctl, &arguments)?;
        Ok(parse_states(&String::from_utf8_lossy(&output.stdout)))
    }

    /// `systemctl status` on the user's terminal, with `lines` log lines.
    pub fn status(&self, units: &[String], lines: usize) -> CliResult<i32> {
        if units.is_empty() {
            return Ok(0);
        }
        let lines = lines.to_string();
        let mut arguments = vec!["status", "--no-pager", "-l", "-n", &lines, "--"];
        arguments.extend(as_text(units));
        self.attached(&self.systemctl, &arguments)
    }

    /// `journalctl` for the units on the user's terminal: the last `lines`
    /// entries, and then following when `follow` is set.
    pub fn journal(&self, units: &[String], lines: usize, follow: bool) -> CliResult<i32> {
        let units = as_text(units);
        if units.is_empty() {
            return Ok(0);
        }
        let lines = lines.to_string();
        let mut arguments = Vec::new();
        for unit in &units {
            arguments.push(format!("--unit={unit}"));
        }
        arguments.push("--lines".to_string());
        arguments.push(lines);
        arguments.push(if follow { "--follow" } else { "--no-pager" }.to_string());
        let arguments = arguments.iter().map(String::as_str).collect::<Vec<_>>();
        self.attached(&self.journalctl, &arguments)
    }
}

fn as_text(units: &[String]) -> Vec<&str> {
    units.iter().map(String::as_str).collect()
}

/// Why a program of systemd's could not be run. A machine without systemd,
/// such as a container or a Mac, simply has none to run.
fn could_not_run(program: &Path, error: &std::io::Error) -> CliError {
    if error.kind() == std::io::ErrorKind::NotFound {
        return CliError::with_help(
            format!("{} is not on this machine", program.display()),
            "rbm needs systemd to run services; a container or macOS has none".to_string(),
        );
    }
    CliError::failure(format!("could not run {}: {error}", program.display()))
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
    fn a_command_line_is_quoted_the_way_it_could_be_typed() {
        assert_eq!(
            "/usr/bin/systemctl start -- a.service b.service",
            command_line(
                Path::new("/usr/bin/systemctl"),
                &["start", "--", "a.service", "b.service"]
            )
        );
        assert_eq!(
            "journalctl --unit a --lines 200",
            command_line(Path::new("journalctl"), &["--unit", "a", "--lines", "200"])
        );
    }
}
