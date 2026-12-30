//! Talking to launchd, through `launchctl`.
//!
//! launchd keeps no state of its own to reload: every start bootstraps the
//! plist as it is on disk, so a service always runs the file rbm wrote last.
//! Whether a daemon comes at the next boot is an override apart, which `enable`
//! and `disable` set, and that is where rbm keeps a service that starts only
//! when named: disabled there, as a unit of systemd's is that is not enabled.
//!
//! The plist directory is the only place rbm keeps state, as a unit directory
//! is under systemd: see [`super::plist`].

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Child;

use super::manager::{Exit, Manager, Runner, UnitState};
use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::config::Flavour;
use crate::cli::shell::Shell;

pub struct Launchd<'a> {
    runner: Runner<'a>,
    launchctl: PathBuf,
    tail: PathBuf,
    /// The directories the plists of the machine are in; the first is where
    /// those not in place are bootstrapped from.
    directories: Vec<PathBuf>,
}

/// The domain of the daemons of rbm: the system's, as root starts them.
const DOMAIN: &str = "system";
/// What `launchctl` exits with where there is no such service in the domain.
const UNKNOWN: i32 = 113;
/// And what it says then.
const NOT_FOUND: &str = "Could not find service";
/// Why this machine may have no `launchctl`.
const NEEDS: &str = "rbm needs launchd to run services, which macOS has";

impl<'a> Launchd<'a> {
    /// Talk to the real `launchctl`, or to the stand-in that `RBM_LAUNCHCTL`
    /// names, over the plists of `directories`.
    pub fn new(shell: &'a Shell, verbose: bool, dry_run: bool, directories: Vec<PathBuf>) -> Self {
        Self::detached(shell, verbose, dry_run, directories)
            .launchctl(Runner::program(
                Flavour::Launchd.stand_in(),
                Flavour::Launchd.program(),
            ))
            .tail(Runner::program("RBM_TAIL", "tail"))
    }

    /// The same runner without any command set, for tests that bring their own.
    pub fn detached(
        shell: &'a Shell,
        verbose: bool,
        dry_run: bool,
        directories: Vec<PathBuf>,
    ) -> Self {
        Self {
            runner: Runner::new(shell, verbose, dry_run, NEEDS),
            launchctl: PathBuf::new(),
            tail: PathBuf::new(),
            directories,
        }
    }

    pub fn launchctl(mut self, program: PathBuf) -> Self {
        self.launchctl = program;
        self
    }

    pub fn tail(mut self, program: PathBuf) -> Self {
        self.tail = program;
        self
    }

    /// The plist of a unit that is in place, in whichever directory it is.
    fn in_place(&self, unit: &str) -> Option<PathBuf> {
        self.directories
            .iter()
            .map(|directory| plist_path(directory, unit))
            .find(|path| path.is_file())
    }

    /// What `launchctl print` says of a unit: `None` where there is no such
    /// service in the domain.
    fn printed(&self, unit: &str) -> CliResult<Option<Report>> {
        let service = service(unit);
        let arguments = ["print", service.as_str()];
        let output = self.runner.asked(&self.launchctl, &arguments)?;
        if output.status.success() {
            return Ok(Some(Report::read(&String::from_utf8_lossy(&output.stdout))));
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        if output.status.code() == Some(UNKNOWN) || stderr.contains(NOT_FOUND) {
            return Ok(None);
        }
        Err(self.runner.refused(&self.launchctl, &arguments, &output))
    }

    /// Whether a unit is loaded into the domain. On a dry run nothing is
    /// asked, and nothing is loaded.
    fn loaded(&self, unit: &str) -> CliResult<bool> {
        Ok(!self.is_dry_run() && self.printed(unit)?.is_some())
    }

    fn running(&self, unit: &str) -> CliResult<bool> {
        Ok(self.printed(unit)?.is_some_and(|report| report.running))
    }

    /// The services kept from the boot, as `launchctl print-disabled` lists
    /// them: nothing where it cannot be asked.
    fn disabled(&self) -> HashSet<String> {
        let Some(output) = self
            .runner
            .ask(&self.launchctl, &["print-disabled", DOMAIN])
        else {
            return HashSet::new();
        };
        if output.status.success() {
            parse_disabled(&String::from_utf8_lossy(&output.stdout))
        } else {
            HashSet::new()
        }
    }

    /// `launchctl <verb> system/<label>`, and a failure fails the operation.
    fn one(&self, verb: &str, unit: &str) -> CliResult<()> {
        self.one_named(verb, unit).map(|_| ())
    }

    fn one_named(&self, verb: &str, unit: &str) -> CliResult<std::process::Output> {
        let service = service(unit);
        self.runner.run(&self.launchctl, &[verb, service.as_str()])
    }

    /// Bootstrap the service from the plist as it is on disk now, taken out
    /// first where it is loaded.
    fn load(&self, unit: &str) -> CliResult<()> {
        if self.loaded(unit)? {
            self.one("bootout", unit)?;
        }
        let Some(directory) = self.directories.first() else {
            return Err(CliError::failure(
                "no directory is named for the plists of launchd",
            ));
        };
        let plist = self
            .in_place(unit)
            .unwrap_or_else(|| plist_path(directory, unit))
            .display()
            .to_string();
        self.runner
            .run(&self.launchctl, &["bootstrap", DOMAIN, plist.as_str()])
            .map(|_| ())
    }

    /// What launchd knows of a unit, in the words of systemd. A plist in
    /// place that is not loaded comes at the next boot, unless it is
    /// disabled; nothing else is known.
    fn state(&self, unit: &str, disabled: &HashSet<String>) -> CliResult<UnitState> {
        let at_boot = if disabled.contains(&label(unit)) {
            "disabled"
        } else {
            "enabled"
        };
        let Some(report) = self.printed(unit)? else {
            return Ok(match self.in_place(unit) {
                Some(_) => loaded(unit, "inactive", "dead", at_boot),
                None => UnitState {
                    id: unit.to_string(),
                    load_state: "not-found".to_string(),
                    active_state: "inactive".to_string(),
                    sub_state: "dead".to_string(),
                    unit_file_state: String::new(),
                    description: String::new(),
                    restarts: None,
                    active_for: None,
                    result: None,
                    exit: None,
                },
            });
        };
        let (active, sub) = if report.running {
            ("active", "running")
        } else if report.failed {
            ("failed", "dead")
        } else {
            ("inactive", "dead")
        };
        let mut state = loaded(unit, active, sub, at_boot);
        // launchd counts no restarts and dates no start, but says how the
        // last run ended.
        state.exit = report.exit;
        Ok(state)
    }

    /// Start each service from its file as it is now, and keep its boot as it
    /// was: one that starts only on demand, or that was disabled already, is
    /// enabled to be bootstrapped and disabled again.
    fn bring_up(&self, units: &[String], on_demand: bool) -> CliResult<()> {
        if units.is_empty() {
            return Ok(());
        }
        // On a dry run nothing is asked, and nothing is disabled after.
        let disabled = if self.is_dry_run() {
            HashSet::new()
        } else {
            self.disabled()
        };
        for unit in units {
            let again = on_demand || disabled.contains(&label(unit));
            self.one("enable", unit)?;
            self.load(unit)?;
            if again {
                self.one("disable", unit)?;
            }
        }
        Ok(())
    }
}

impl Manager for Launchd<'_> {
    fn flavour(&self) -> Flavour {
        Flavour::Launchd
    }

    fn is_dry_run(&self) -> bool {
        self.runner.is_dry_run()
    }

    /// Nothing to make it read again: every start takes the plist as it is.
    fn reload(&self) -> CliResult<()> {
        Ok(())
    }

    fn enable_now(&self, units: &[String]) -> CliResult<()> {
        for unit in units {
            self.one("enable", unit)?;
            // Running already: left as it is. Otherwise from its file, which
            // starts it; on a dry run that is what is planned.
            if self.is_dry_run() || !self.running(unit)? {
                self.load(unit)?;
            }
        }
        Ok(())
    }

    fn enable(&self, units: &[String]) -> CliResult<()> {
        for unit in units {
            self.one("enable", unit)?;
        }
        Ok(())
    }

    fn start(&self, units: &[String]) -> CliResult<()> {
        self.bring_up(units, false)
    }

    fn start_only(&self, units: &[String]) -> CliResult<()> {
        self.bring_up(units, true)
    }

    fn restart(&self, units: &[String]) -> CliResult<()> {
        for unit in units {
            self.load(unit)?;
        }
        Ok(())
    }

    fn stop(&self, units: &[String]) -> CliResult<()> {
        for unit in units {
            // On a dry run nothing can be asked, and every stop is listed.
            if self.is_dry_run() || self.loaded(unit)? {
                self.one("bootout", unit)?;
            }
        }
        Ok(())
    }

    fn disable_now(&self, units: &[String]) {
        for unit in units {
            self.runner
                .leniently(&self.launchctl, &["bootout", &service(unit)]);
            self.runner
                .leniently(&self.launchctl, &["disable", &service(unit)]);
        }
    }

    /// Enabled again, which clears the override: the label leaves nothing
    /// behind in launchd with its file.
    fn take_down(&self, units: &[String]) {
        for unit in units {
            self.runner
                .leniently(&self.launchctl, &["bootout", &service(unit)]);
            self.runner
                .leniently(&self.launchctl, &["enable", &service(unit)]);
        }
    }

    /// A daemon in place comes at the next boot unless it is disabled, which
    /// is what a unit file alone never does under systemd.
    fn park(&self, units: &[String]) -> CliResult<()> {
        for unit in units {
            self.one("disable", unit)?;
        }
        Ok(())
    }
    fn forget_failures(&self) {}

    fn known(&self, units: &[String]) -> Option<Vec<UnitState>> {
        if units.is_empty() || self.is_dry_run() {
            return None;
        }
        let disabled = self.disabled();
        Some(
            units
                .iter()
                .filter_map(|unit| self.state(unit, &disabled).ok())
                .collect(),
        )
    }

    fn show(&self, units: &[String]) -> CliResult<Vec<UnitState>> {
        let disabled = self.disabled();
        units
            .iter()
            .map(|unit| self.state(unit, &disabled))
            .collect()
    }

    /// What `launchctl print` says of each service on the user's terminal,
    /// its last log lines with it; the exit code of the last is passed on.
    fn status(&self, units: &[String], _lines: usize) -> CliResult<i32> {
        let mut code = 0;
        for unit in units {
            let service = service(unit);
            code = self
                .runner
                .attached(&self.launchctl, &["print", service.as_str()])?;
        }
        Ok(code)
    }

    /// `tail` of the log file of each service: the last `lines`, and
    /// following when `follow` is set. One process per file, so each is read
    /// with its service; a service without a log yet shows nothing.
    fn log_sources(
        &self,
        services: &[(String, PathBuf)],
        lines: usize,
        follow: bool,
    ) -> CliResult<Vec<(Child, Option<String>)>> {
        let mut started = Vec::new();
        for (unit, file) in services.iter().filter(|(_, file)| file.is_file()) {
            let mut arguments = vec!["-n".to_string(), lines.to_string()];
            if follow {
                arguments.push("-F".to_string());
            }
            arguments.push("--".to_string());
            arguments.push(file.display().to_string());
            let child = self.runner.started(&self.tail, &arguments)?;
            started.extend(child.map(|child| (child, Some(unit.clone()))));
        }
        Ok(started)
    }

    /// launchd dates no start, but says which process runs the service.
    fn process(&self, unit: &str) -> CliResult<Option<String>> {
        Ok(self.printed(unit)?.and_then(|report| report.pid))
    }
}

/// What a unit is to launchd: `talker`, without the suffix of systemd.
fn label(unit: &str) -> String {
    Flavour::Launchd.identity(unit)
}

/// The service as `launchctl` names it: `system/talker`.
fn service(unit: &str) -> String {
    format!("{DOMAIN}/{}", label(unit))
}

/// Where the plist of a unit goes in a directory.
fn plist_path(directory: &Path, unit: &str) -> PathBuf {
    directory.join(Flavour::Launchd.file_name(&label(unit)))
}

/// A unit in the domain, as systemd would report it; `at_boot` is whether its
/// file starts it at the next boot.
fn loaded(unit: &str, active: &str, sub: &str, at_boot: &str) -> UnitState {
    UnitState {
        id: unit.to_string(),
        load_state: "loaded".to_string(),
        active_state: active.to_string(),
        sub_state: sub.to_string(),
        unit_file_state: at_boot.to_string(),
        description: String::new(),
        restarts: None,
        active_for: None,
        result: None,
        exit: None,
    }
}

/// The labels kept from the boot, out of what `launchctl print-disabled`
/// says: `"com.apple.foo" => disabled`, one a line.
fn parse_disabled(text: &str) -> HashSet<String> {
    text.lines()
        .filter_map(|line| {
            let (name, state) = line.trim().strip_prefix('"')?.split_once("\" => ")?;
            (state.trim() == "disabled").then(|| name.to_string())
        })
        .collect()
}

/// What `launchctl print` says of a service that matters here.
struct Report {
    running: bool,
    failed: bool,
    /// How the last run ended, where the report says.
    exit: Option<Exit>,
    /// The process of the service, where it runs: `pid = 4242`.
    pid: Option<String>,
}

impl Report {
    fn read(text: &str) -> Self {
        let value = |key: &str| {
            text.lines()
                .map(str::trim_start)
                .find_map(|line| line.strip_prefix(key))
        };
        let running = value("state = ").is_some_and(|state| state == "running");
        let code = value("last exit code = ").and_then(|code| code.trim().parse().ok());
        let pid = running
            .then(|| value("pid = "))
            .flatten()
            .map(|pid| pid.trim().to_string())
            .filter(|pid| !pid.is_empty());
        // One that ended otherwise than well: by a code that is not zero, or by a signal.
        let failed = !running
            && (code.is_some_and(|code| code != 0)
                || value("last terminating signal = ").is_some());
        // A signal is told by its number where launchd has one, as `Killed: 9`, and by its word otherwise.
        let signal = value("last terminating signal = ").map(|said| {
            let said = said.trim();
            said.rsplit(": ")
                .next()
                .filter(|last| last.parse::<i32>().is_ok())
                .unwrap_or(said.split_once(": ").map_or(said, |(word, _)| word))
                .to_string()
        });
        let exit = match (signal, code) {
            (Some(signal), _) => Some(Exit::Signal(signal)),
            (None, Some(code)) if code != 0 => Some(Exit::Status(code)),
            _ => None,
        };
        Self {
            running,
            failed,
            exit,
            pid,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_unit_is_a_label_and_a_service_of_the_system_domain() {
        assert_eq!("talker", label("talker.service"));
        assert_eq!("system/talker", service("talker.service"));
        assert_eq!(
            Path::new("/Library/LaunchDaemons/talker.plist"),
            plist_path(Path::new("/Library/LaunchDaemons"), "talker.service")
        );
    }

    #[test]
    fn what_is_kept_from_the_boot_is_read_out_of_the_disabled_services() {
        let text = "disabled services = {\n\t\"com.apple.foo\" => disabled\n\t\"com.apple.bar\" => enabled\n\t\"talker\" => disabled\n}\n";
        assert_eq!(
            HashSet::from(["com.apple.foo".to_string(), "talker".to_string()]),
            parse_disabled(text)
        );
        assert!(parse_disabled("").is_empty());
    }

    #[test]
    fn a_report_says_whether_the_service_runs_and_whether_it_ended_badly() {
        let report = |lines: &[&str]| {
            Report::read(&format!(
                "system/a = {{\n\tactive count = 1\n{}\n}}\n",
                lines.join("\n")
            ))
        };
        let running = report(&["\tstate = running", "\tlast exit code = 1"]);
        assert!(
            running.running && !running.failed,
            "running, whatever came before"
        );
        assert_eq!(Some(Exit::Status(1)), running.exit);
        let exited = report(&["\tstate = exited", "\tlast exit code = 0"]);
        assert!(!exited.running && !exited.failed);
        assert_eq!(None, exited.exit);
        let failed = report(&["\tstate = exited", "\tlast exit code = 134"]);
        assert!(!failed.running && failed.failed);
        assert_eq!(Some(Exit::Status(134)), failed.exit);
        let signalled = report(&["\tstate = exited", "\tlast terminating signal = Kill"]);
        assert!(!signalled.running && signalled.failed);
        assert_eq!(Some(Exit::Signal("Kill".into())), signalled.exit);
        let numbered = report(&["\tstate = exited", "\tlast terminating signal = Killed: 9"]);
        assert_eq!(Some(Exit::Signal("9".into())), numbered.exit);
        let never = report(&["\tstate = waiting"]);
        assert!(!never.running && !never.failed);
        assert_eq!(None, never.exit);
    }
}
