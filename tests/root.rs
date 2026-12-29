//! A command that needs root, run from a terminal without `sudo`, asks for
//! the password itself: it runs again through `sudo` with the same arguments,
//! which asks on the terminal, on standard input where that is the only
//! terminal, or by the program `SUDO_ASKPASS` names. A stand-in for `sudo`
//! writes down what it was asked to run, and runs it with the stand-in for
//! `systemctl`, as root would have the real one. Without any of these, without
//! systemd, or where `sudo` was used already, the command is refused as
//! before. What needs no root comes first, so that a wrong name is told
//! without a password being asked for; a dry run needs no root at all, and
//! neither does a command that finds its work done: `prune` with nothing to
//! prune, `install` with every unit file in place already, `uninstall` with
//! none in place, and `start` with its kind when every service is as asked
//! already. A file only root may write is asked for the same way, before the
//! first question. As root none of this is asked for, so the tests of the
//! password wait under root, where the command would only run, and where
//! systemd is not running, as the command is refused for that first.

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

/// What stands in for `sudo`: it writes down what it was asked, then runs the
/// command as root would, after `sudo` has noted who asked.
const SUDO: &str = r#"#!/bin/sh
printf '%s\n' "$@" > "$FAKE_SUDO_LOG"
while [ "$1" != -- ]; do shift; done
shift
SUDO_USER=ros RBM_SYSTEMCTL="$FAKE_SYSTEMCTL" exec "$@"
"#;

/// What stands in for `journalctl`: one entry of the journal, and the status
/// it exits with, which `rbm logs` passes on.
const JOURNALCTL: &str = "#!/bin/sh\necho '{\"__REALTIME_TIMESTAMP\":\"1798500000000000\",\"PRIORITY\":\"6\",\"_SYSTEMD_UNIT\":\"talker.service\",\"MESSAGE\":\"from the journal\"}'\nexit 3\n";

const NEEDS_ROOT: &str = "`rbm install` changes system services, which needs root";

/// What comes before the password is asked for: the same few words whether it
/// is a command, the journal or a file that needs root.
const NOTE: &str = "note: needs root, elevating";

fn is_root() -> bool {
    uzers::get_effective_uid() == 0
}

/// The config of a workspace with the service `talker`, whose units go to
/// `units`: a run as root writes them there.
fn talker(units: &Path) -> String {
    format!(
        "[systemd]\nunit_dir = \"{}\"\n\n[[services]]\nname = \"talker\"\ncommand = \"ros2 run demo_nodes_cpp talker\"\n",
        units.display()
    )
}

/// A machine for the tests: a workspace with one service, its directory of
/// units, and beside it a directory with the stand-ins for `sudo`, `journalctl`
/// and `systemctl`: where none is on the `PATH`, no password is asked for, so
/// the tests bring their own whatever the machine has.
struct Machine {
    /// Keeps the files of the machine in place.
    _temp: tempfile::TempDir,
    workspace: PathBuf,
    /// The config of the workspace.
    config: PathBuf,
    /// Where the units of the workspace go.
    units: PathBuf,
    bin: PathBuf,
    /// With `script` and `sudo` alone on it: the `PATH` of a machine without
    /// systemd.
    tools: PathBuf,
    /// The `systemctl` the run as root gets.
    systemctl: PathBuf,
    /// What that `systemctl` says it knows of units, once a test writes it.
    states: PathBuf,
    /// What `sudo` was asked, when it was.
    asked: PathBuf,
}

impl Machine {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().join("ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let config = workspace.join("rbm.toml");
        let units = temp.path().join("units");
        std::fs::create_dir_all(&units).unwrap();
        std::fs::write(&config, talker(&units)).unwrap();
        let bin = temp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("sudo"), SUDO).unwrap();
        std::fs::set_permissions(bin.join("sudo"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(bin.join("journalctl"), JOURNALCTL).unwrap();
        std::fs::set_permissions(
            bin.join("journalctl"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        support::fake_systemctl(&bin, &temp.path().join("systemctl.log"));
        let tools = temp.path().join("tools");
        std::fs::create_dir_all(&tools).unwrap();
        std::os::unix::fs::symlink(
            support::which("script").expect("script is installed"),
            tools.join("script"),
        )
        .unwrap();
        std::os::unix::fs::symlink(bin.join("sudo"), tools.join("sudo")).unwrap();
        let systemctl = bin.join("systemctl");
        let states = temp.path().join("systemctl.states");
        let asked = temp.path().join("sudo.log");
        Self {
            _temp: temp,
            workspace,
            config,
            units,
            bin,
            tools,
            systemctl,
            states,
            asked,
        }
    }

    /// The config of the workspace, as the tests name it on the command line.
    fn config(&self) -> &str {
        self.config.to_str().unwrap()
    }

    /// What systemd knows of `units` from now on, each as
    /// `(unit, active, enabled)`.
    fn systemd_says(&self, units: &[(&str, &str, &str)]) {
        std::fs::write(&self.states, support::states_of(units)).unwrap();
    }

    /// `install` on the workspace, each word as it was typed.
    fn command(&self) -> [&str; 3] {
        ["--config", self.config(), "install"]
    }

    /// The unit file of `talker`, once written.
    fn unit(&self) -> PathBuf {
        self.units.join("talker.service")
    }

    /// The `PATH` of this test with the stand-ins in front of it.
    fn path(&self) -> String {
        let path = std::env::var("PATH").unwrap_or_default();
        format!("{}:{path}", self.bin.display())
    }

    /// What a run gets in its environment: `path` as its `PATH`, and no
    /// `SUDO_USER`, or one, as `sudo -u` leaves it.
    fn environment<'a>(
        &'a self,
        path: &'a str,
        sudo_user: Option<&'a str>,
    ) -> Vec<(&'static str, &'a str)> {
        vec![
            ("PATH", path),
            ("FAKE_SUDO_LOG", self.asked.to_str().unwrap()),
            ("FAKE_SYSTEMCTL", self.systemctl.to_str().unwrap()),
            ("SUDO_USER", sudo_user.unwrap_or("")),
        ]
    }

    /// What the terminal showed when `arguments` ran there: a terminal that
    /// controls the command, where `sudo` asks for the password itself. Once
    /// `wait_for` has come up, `keys` are pressed.
    fn on_a_terminal(
        &self,
        directory: &Path,
        arguments: &[&str],
        wait_for: Option<&str>,
        keys: &[u8],
    ) -> String {
        support::on_a_terminal(
            directory,
            &self.environment(&self.path(), None),
            arguments,
            wait_for,
            keys,
        )
    }

    /// What the terminal showed when `arguments` ran under a pseudo-terminal
    /// that controls nothing, as a tool gives a command: there `sudo` has no
    /// `/dev/tty` to ask on.
    fn on_a_pty(&self, arguments: &[&str]) -> String {
        support::on_a_pty_without_a_terminal(
            &self.workspace,
            &self.environment(&self.path(), None),
            arguments,
        )
    }

    /// What a run from a script printed, with no terminal at all, from
    /// `directory`, with `variables` added to its environment.
    fn without_a_terminal(
        &self,
        directory: &Path,
        variables: &[(&str, &str)],
        arguments: &[&str],
    ) -> Output {
        support::program()
            .envs(self.environment(&self.path(), None))
            .envs(variables.iter().copied())
            .args(arguments)
            .current_dir(directory)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    /// Whether `sudo` was asked at all.
    fn sudo_was_asked(&self) -> bool {
        self.asked.exists()
    }

    /// What `sudo` was given: its options before `--`, then what it was asked
    /// to run after it: this program by its absolute path, then the words that
    /// were typed.
    fn what_sudo_was_given(&self) -> (Vec<String>, Vec<String>) {
        let program = std::fs::canonicalize(env!("CARGO_BIN_EXE_rbm")).unwrap();
        let asked: Vec<String> = std::fs::read_to_string(&self.asked)
            .unwrap()
            .lines()
            .map(String::from)
            .collect();
        let separator = asked
            .iter()
            .position(|word| word == "--")
            .expect("`--` before the command");
        assert_eq!(
            program,
            std::fs::canonicalize(&asked[separator + 1]).unwrap(),
            "{asked:?}"
        );
        (asked[..separator].to_vec(), asked[separator + 2..].to_vec())
    }

    /// Where `sudo` was told to ask for the password: nothing where that is
    /// the terminal.
    fn sudo_options(&self) -> Vec<String> {
        self.what_sudo_was_given().0
    }

    /// The words `sudo` was asked to run this program with.
    fn what_sudo_was_asked(&self) -> Vec<String> {
        self.what_sudo_was_given().1
    }
}

/// What a run printed, on standard output and on standard error.
fn text(output: &Output) -> String {
    format!("{}{}", support::stdout(output), support::stderr(output))
}

/// The unit files of rbm's under `/etc/systemd/system` whose `rbm.toml` is
/// gone: what a `prune` of the test would take down as well, as whoever runs
/// it.
fn orphans_on_this_machine() -> usize {
    let Ok(entries) = std::fs::read_dir("/etc/systemd/system") else {
        return 0;
    };
    entries
        .flatten()
        .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
        .filter_map(|text| {
            text.lines()
                .rev()
                .find_map(|line| line.strip_prefix("# Managed by rbm from "))
                .map(str::to_string)
        })
        .filter(|origin| !Path::new(origin).is_file())
        .count()
}

#[test]
fn from_a_terminal_the_command_runs_again_through_sudo() {
    // Root is asked for no password, and needs no `sudo`. Where systemd does
    // not run, the command is refused for that before root comes into it.
    if is_root() || !systemd_runs() {
        eprintln!("skipped: root, or no systemd running");
        return;
    }
    let machine = Machine::new();
    let shown = machine.on_a_terminal(&machine.workspace, &machine.command(), None, &[]);
    assert!(shown.contains(NOTE), "{shown}");
    // What needs root, and why, is not said again: the password follows.
    assert!(!shown.contains("changes system services"), "{shown}");
    // Run as root would have: the unit file is in place.
    assert!(
        shown.contains("Writing") && machine.unit().is_file(),
        "{shown}"
    );
    // `sudo` asks on the terminal by itself.
    assert!(machine.sudo_options().is_empty());
    assert_eq!(
        machine.command().map(String::from).to_vec(),
        machine.what_sudo_was_asked()
    );
}

#[test]
fn under_a_terminal_that_controls_nothing_sudo_asks_on_standard_input() {
    // Root is asked for no password, and needs no `sudo`. Where systemd does
    // not run, the command is refused for that before root comes into it.
    if is_root() || !systemd_runs() {
        eprintln!("skipped: root, or no systemd running");
        return;
    }
    let machine = Machine::new();
    let shown = machine.on_a_pty(&machine.command());
    assert!(shown.contains(NOTE), "{shown}");
    assert!(machine.unit().is_file(), "{shown}");
    assert_eq!(
        ["--stdin"].map(String::from).to_vec(),
        machine.sudo_options()
    );
    assert_eq!(
        machine.command().map(String::from).to_vec(),
        machine.what_sudo_was_asked()
    );
}

#[test]
fn where_a_program_is_named_to_ask_with_sudo_asks_by_it() {
    // Root is asked for no password, and needs no `sudo`. Where systemd does
    // not run, the command is refused for that before root comes into it.
    if is_root() || !systemd_runs() {
        eprintln!("skipped: root, or no systemd running");
        return;
    }
    let machine = Machine::new();
    let output = machine.without_a_terminal(
        &machine.workspace,
        &[("SUDO_ASKPASS", "/bin/true")],
        &machine.command(),
    );
    assert_eq!(Some(0), output.status.code(), "{}", text(&output));
    assert!(machine.unit().is_file(), "{}", text(&output));
    assert_eq!(
        ["--askpass"].map(String::from).to_vec(),
        machine.sudo_options()
    );
    assert_eq!(
        machine.command().map(String::from).to_vec(),
        machine.what_sudo_was_asked()
    );
}

#[test]
fn without_a_terminal_it_is_refused() {
    // Root is asked for no password, and needs no `sudo`. Where systemd does
    // not run, the command is refused for that before root comes into it.
    if is_root() || !systemd_runs() {
        eprintln!("skipped: root, or no systemd running");
        return;
    }
    let machine = Machine::new();
    let output = machine.without_a_terminal(&machine.workspace, &[], &machine.command());
    assert_eq!(Some(101), output.status.code());
    let stderr = support::stderr(&output);
    assert!(
        stderr.contains(NEEDS_ROOT) && stderr.contains("rerun it with sudo"),
        "{stderr}"
    );
    assert!(!machine.sudo_was_asked());
    assert!(!machine.unit().exists());
}

#[test]
fn where_sudo_was_used_already_it_is_refused() {
    // Root is asked for no password, and needs no `sudo`. Where systemd does
    // not run, the command is refused for that before root comes into it.
    if is_root() || !systemd_runs() {
        eprintln!("skipped: root, or no systemd running");
        return;
    }
    let machine = Machine::new();
    let shown = support::on_a_terminal(
        &machine.workspace,
        &machine.environment(&machine.path(), Some("ros")),
        &machine.command(),
        None,
        &[],
    );
    assert!(shown.contains(&format!("error: {NEEDS_ROOT}")), "{shown}");
    assert!(!machine.sudo_was_asked());
}

#[test]
fn where_there_is_no_systemd_no_password_is_asked() {
    // Root is asked for no password, and needs no `sudo`.
    if is_root() {
        return;
    }
    let machine = Machine::new();
    // The `PATH` has `sudo`, and no `systemctl`.
    let path = machine.tools.display().to_string();
    let shown = support::on_a_terminal(
        &machine.workspace,
        &machine.environment(&path, None),
        &machine.command(),
        None,
        &[],
    );
    // With systemd as the first process, what is missing is `systemctl` from
    // the `PATH`; without it, what is missing is systemd, said with what to do.
    let expected = if systemd_runs() {
        format!("error: {NEEDS_ROOT}")
    } else {
        NO_SYSTEMD.to_string()
    };
    assert!(shown.contains(&expected), "{shown}");
    assert!(!machine.sudo_was_asked(), "{shown}");
}

/// What is said where systemd is not running, as in a container: one error,
/// and the two lines of help, whatever the command.
const NO_SYSTEMD: &str =
    "error: systemd is not running on this machine, and rbm manages its services through it";
const NO_SYSTEMD_HELP: &str = "help: under WSL, turn it on with `rbm set wsl`, then restart WSL with `wsl --shutdown` in PowerShell\nhelp: in a container, start it with systemd as PID 1";

/// Whether systemd is the first process of the machine the tests run on.
fn systemd_runs() -> bool {
    std::fs::read_to_string("/proc/1/comm").is_ok_and(|comm| comm.trim() == "systemd")
}

#[cfg(target_os = "linux")]
#[test]
fn where_systemd_is_not_running_nothing_is_written_and_the_help_says_what_to_do() {
    // Where systemd runs, the other tests of this file cover the commands.
    if systemd_runs() {
        eprintln!("skipped: systemd runs here");
        return;
    }
    // Said as root too, and nothing is asked of anyone.
    let machine = Machine::new();
    let plan = ["--config", machine.config(), "install"];
    let output = machine.without_a_terminal(&machine.workspace, &[], &plan);
    assert_eq!(Some(101), output.status.code(), "{}", text(&output));
    let said = text(&output);
    assert!(said.contains(NO_SYSTEMD), "{said}");
    assert!(said.contains(NO_SYSTEMD_HELP), "{said}");
    // No advice to become root, which would get no further.
    assert!(!said.contains("rerun it with sudo"), "{said}");
    assert!(!machine.sudo_was_asked(), "{said}");
    assert!(!machine.unit().exists(), "{said}");

    // The same for every command that changes services, and for the ones that
    // only read; a dry run still has its plan to show.
    for verb in [
        "apply", "start", "stop", "restart", "enable", "disable", "status", "logs",
    ] {
        let output = machine.without_a_terminal(
            &machine.workspace,
            &[],
            &["--config", machine.config(), verb],
        );
        let said = text(&output);
        assert_eq!(Some(101), output.status.code(), "{verb}: {said}");
        assert!(said.contains(NO_SYSTEMD), "{verb}: {said}");
        assert!(!said.contains("rerun it with sudo"), "{verb}: {said}");
    }
    let output = machine.without_a_terminal(
        &machine.workspace,
        &[],
        &["--config", machine.config(), "apply", "--dry-run"],
    );
    assert_eq!(Some(0), output.status.code(), "{}", text(&output));
    assert!(text(&output).contains("Planned write talker.service"));
    assert!(!machine.unit().exists());
}

#[test]
fn a_wrong_name_is_told_without_a_password_being_asked_for() {
    let machine = Machine::new();
    for verb in ["install", "stop"] {
        let words = ["--config", machine.config(), verb, "drivr"];
        let shown = machine.on_a_terminal(&machine.workspace, &words, None, &[]);
        assert!(
            shown.contains("error: there is no service 'drivr'"),
            "{shown}"
        );
        assert!(shown.contains("the services are: talker"), "{shown}");
        assert!(!shown.contains("needs root"), "{shown}");
        assert!(!machine.sudo_was_asked());
    }
}

#[test]
fn a_dry_run_needs_no_root() {
    let machine = Machine::new();
    let plan = ["--config", machine.config(), "install", "--dry-run"];

    // On a terminal, and from a script: the plan, and no password.
    let shown = machine.on_a_terminal(&machine.workspace, &plan, None, &[]);
    assert!(shown.contains("Planned write talker.service"), "{shown}");
    assert!(!shown.contains(NOTE), "{shown}");
    let output = machine.without_a_terminal(&machine.workspace, &[], &plan);
    assert_eq!(Some(0), output.status.code(), "{}", text(&output));
    assert!(text(&output).contains("Planned write talker.service"));
    assert!(!machine.sudo_was_asked());
    assert!(!machine.unit().exists());

    // The same for the commands on running services.
    for verb in ["start", "stop", "restart", "enable", "disable", "prune"] {
        let output = machine.without_a_terminal(
            &machine.workspace,
            &[],
            &["--config", machine.config(), verb, "--dry-run"],
        );
        assert_eq!(Some(0), output.status.code(), "{verb}: {}", text(&output));
        assert!(!machine.sudo_was_asked(), "{verb}");
    }
    // Where there is no systemd, a dry run still has its plan to show.
    let path = machine.tools.display().to_string();
    let output = support::program()
        .envs(machine.environment(&path, None))
        .args(plan)
        .current_dir(&machine.workspace)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(Some(0), output.status.code(), "{}", text(&output));
    assert!(text(&output).contains("Planned write talker.service"));
}

#[test]
fn prune_asks_for_root_only_once_something_is_found_to_prune() {
    // Root is asked for no password, and needs no `sudo`. Where systemd does
    // not run, the command is refused for that before root comes into it.
    if is_root() || !systemd_runs() {
        eprintln!("skipped: root, or no systemd running");
        return;
    }
    if orphans_on_this_machine() > 0 {
        // What is someone's on this machine would be in the plan as well.
        return;
    }
    let machine = Machine::new();
    let plan = ["--config", machine.config(), "prune"];

    // Nothing to prune: said, and no password.
    let shown = machine.on_a_terminal(&machine.workspace, &plan, None, &[]);
    assert!(shown.contains("nothing to prune"), "{shown}");
    assert!(!machine.sudo_was_asked(), "{shown}");

    // A unit whose `rbm.toml` is gone: the password comes first, then the
    // list and the question, which is answered with no.
    std::fs::write(
        machine.units.join("ghost.service"),
        "[Unit]\nDescription=g\n\n# Managed by rbm from /gone/robot/rbm.toml\n",
    )
    .unwrap();
    let shown = machine.on_a_terminal(
        &machine.workspace,
        &plan,
        Some("Stop, disable and remove them?"),
        b"no\r",
    );
    assert!(shown.contains(NOTE), "{shown}");
    assert!(shown.contains("ghost.service"), "{shown}");
    assert!(shown.contains("nothing was pruned"), "{shown}");
    assert!(machine.units.join("ghost.service").is_file(), "{shown}");
    assert_eq!(
        plan.map(String::from).to_vec(),
        machine.what_sudo_was_asked()
    );
}

#[test]
fn install_and_uninstall_ask_for_root_only_with_something_to_do() {
    // Root is asked for no password, and needs no `sudo`. Where systemd does
    // not run, the command is refused for that before root comes into it.
    if is_root() || !systemd_runs() {
        eprintln!("skipped: root, or no systemd running");
        return;
    }
    let machine = Machine::new();
    let uninstall = ["--config", machine.config(), "uninstall"];

    // No unit file in place: nothing to uninstall, said, and no password.
    let shown = machine.on_a_terminal(&machine.workspace, &uninstall, None, &[]);
    assert!(
        shown.contains("note: nothing to uninstall: talker.service is not installed"),
        "{shown}"
    );
    assert!(!machine.sudo_was_asked(), "{shown}");

    // The first `install` asks for the password, and writes.
    let shown = machine.on_a_terminal(&machine.workspace, &machine.command(), None, &[]);
    assert!(shown.contains(NOTE), "{shown}");
    assert!(machine.unit().is_file(), "{shown}");

    // Again, the unit file is in place already: said, and no password.
    std::fs::remove_file(&machine.asked).unwrap();
    let shown = machine.on_a_terminal(&machine.workspace, &machine.command(), None, &[]);
    assert!(shown.contains("Unchanged talker.service"), "{shown}");
    assert!(shown.contains("1 unit file in place already"), "{shown}");
    assert!(!shown.contains(NOTE), "{shown}");
    assert!(!machine.sudo_was_asked(), "{shown}");

    // Now there is something to uninstall.
    let shown = machine.on_a_terminal(&machine.workspace, &uninstall, None, &[]);
    assert!(shown.contains(NOTE), "{shown}");
    assert!(!machine.unit().exists(), "{shown}");
}

#[test]
fn start_asks_for_root_only_once_a_service_is_not_running_already() {
    // Root is asked for no password, and needs no `sudo`. Where systemd does
    // not run, the command is refused for that before root comes into it.
    if is_root() || !systemd_runs() {
        eprintln!("skipped: root, or no systemd running");
        return;
    }
    let machine = Machine::new();
    let start = ["--config", machine.config(), "start"];

    // systemd says `talker` runs: nothing to start, said, and no password.
    machine.systemd_says(&[("talker.service", "active", "enabled")]);
    let shown = machine.on_a_terminal(&machine.workspace, &start, None, &[]);
    assert!(
        shown.contains("note: nothing to start: talker.service is running already"),
        "{shown}"
    );
    assert!(!machine.sudo_was_asked(), "{shown}");

    // Down: the password comes first, as before.
    machine.systemd_says(&[("talker.service", "inactive", "enabled")]);
    let shown = machine.on_a_terminal(&machine.workspace, &start, None, &[]);
    assert!(shown.contains(NOTE), "{shown}");
    assert_eq!(
        start.map(String::from).to_vec(),
        machine.what_sudo_was_asked()
    );
}

#[test]
fn a_file_that_only_root_may_write_is_written_as_root() {
    if is_root() {
        // Root may write anywhere, and asks nobody.
        return;
    }
    let machine = Machine::new();
    let locked = machine._temp.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
    let file = locked.join("rbm.toml");
    let locked_mode = || std::fs::Permissions::from_mode(0o555);
    let open_mode = || std::fs::Permissions::from_mode(0o755);

    // A dry run plans it as anyone.
    let planned = machine.without_a_terminal(&locked, &[], &["init", "--dry-run"]);
    // From a script, where nobody could answer, it is refused.
    let refused = machine.without_a_terminal(&locked, &[], &["init"]);
    std::fs::set_permissions(&locked, open_mode()).unwrap();
    assert_eq!(Some(0), planned.status.code(), "{}", text(&planned));
    assert!(
        text(&planned).contains("Planned write"),
        "{}",
        text(&planned)
    );
    assert_eq!(Some(101), refused.status.code(), "{}", text(&refused));
    assert!(
        text(&refused).contains(&format!("error: writing {} needs root", file.display()))
            && text(&refused).contains("rerun it with sudo"),
        "{}",
        text(&refused)
    );
    assert!(!machine.sudo_was_asked());

    // On a terminal, before the first question: the stand-in for `sudo` runs
    // the command again as whoever runs the test, which is refused in turn.
    std::fs::set_permissions(&locked, locked_mode()).unwrap();
    let shown = machine.on_a_terminal(&locked, &["init"], None, &[]);
    std::fs::set_permissions(&locked, open_mode()).unwrap();
    assert!(shown.contains(NOTE), "{shown}");
    assert_eq!(
        ["init"].map(String::from).to_vec(),
        machine.what_sudo_was_asked()
    );
}

#[test]
fn add_and_submodule_remove_on_a_file_only_root_may_write_ask_first() {
    if is_root() {
        return;
    }
    let machine = Machine::new();
    std::fs::write(
        &machine.config,
        format!("submodules = [\"sub\"]\n{}", talker(&machine.units)),
    )
    .unwrap();
    let read_only = || std::fs::Permissions::from_mode(0o444);
    let command = ["--config", machine.config(), "submodule", "remove", "sub"];

    // From a script: refused, before the question about it.
    std::fs::set_permissions(&machine.config, read_only()).unwrap();
    let refused = machine.without_a_terminal(&machine.workspace, &[], &command);
    std::fs::set_permissions(&machine.config, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(Some(101), refused.status.code(), "{}", text(&refused));
    let shown = text(&refused);
    assert!(
        shown.contains(&format!(
            "error: writing {} needs root",
            machine.config.display()
        )) && !shown.contains("Unregister sub?"),
        "{shown}"
    );
    assert!(!machine.sudo_was_asked());

    // On a terminal, `sudo` is asked with the same words.
    std::fs::set_permissions(&machine.config, read_only()).unwrap();
    let shown = machine.on_a_terminal(&machine.workspace, &command, None, &[]);
    std::fs::set_permissions(&machine.config, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(shown.contains(NOTE), "{shown}");
    assert_eq!(
        command.map(String::from).to_vec(),
        machine.what_sudo_was_asked()
    );

    // The wizard of `add` as well, before anything is discovered.
    let _ = std::fs::remove_file(&machine.asked);
    std::fs::set_permissions(&machine.config, read_only()).unwrap();
    let refused = machine.without_a_terminal(
        &machine.workspace,
        &[],
        &["--config", machine.config(), "add", "--all-packages"],
    );
    std::fs::set_permissions(&machine.config, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(Some(101), refused.status.code(), "{}", text(&refused));
    assert!(
        text(&refused).contains("needs root") && !text(&refused).contains("Discovering"),
        "{}",
        text(&refused)
    );
    assert!(!machine.sudo_was_asked());
}

#[test]
fn logs_reads_the_journal_as_whoever_runs_it() {
    let machine = Machine::new();
    // With a stand-in for `journalctl` the call is made as whoever runs it,
    // whatever the journal of this machine allows, and its status is passed
    // on: no root is asked for.
    let read = machine.without_a_terminal(
        &machine.workspace,
        &[(
            "RBM_JOURNALCTL",
            machine.bin.join("journalctl").to_str().unwrap(),
        )],
        &["--config", machine.config(), "logs", "--recent"],
    );
    assert_eq!(Some(3), read.status.code(), "{}", text(&read));
    assert!(support::stdout(&read).contains("from the journal"));
    assert!(!machine.sudo_was_asked());
}

#[test]
fn add_with_apply_asks_for_root_before_the_wizard() {
    // Root is asked for no password, and needs no `sudo`. Where systemd does
    // not run, the command is refused for that before root comes into it.
    if is_root() || !systemd_runs() {
        eprintln!("skipped: root, or no systemd running");
        return;
    }
    let machine = Machine::new();
    // By the long flag and by its short form, `-a`.
    for flag in ["--apply", "-a"] {
        let output = support::rbm_run(&machine.workspace, &["add", flag]);
        assert_eq!(Some(101), output.status.code(), "{flag}");
        let stderr = support::stderr(&output);
        assert!(
            stderr.contains("`rbm add --apply` changes system services, which needs root"),
            "{flag}: {stderr}"
        );
        assert!(!stderr.contains("Discovering"), "{flag}: {stderr}");
    }
}
