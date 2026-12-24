//! A command that needs root, run from a terminal without `sudo`, asks for
//! the password itself: it runs again through `sudo` with the same arguments,
//! which asks on the terminal, on standard input where that is the only
//! terminal, or by the program `SUDO_ASKPASS` names. A stand-in for `sudo`
//! writes down what it was asked to run, and runs it with the stand-in for
//! `systemctl`, as root would have the real one. Without any of these, without
//! systemd, or where `sudo` was used already, the command is refused as
//! before. What needs no root comes first, so that a wrong name is told
//! without a password being asked for.

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Output, Stdio};

/// What stands in for `sudo`: it writes down what it was asked, then runs the
/// command as root would, after `sudo` has noted who asked.
const SUDO: &str = r#"#!/bin/sh
printf '%s\n' "$@" > "$FAKE_SUDO_LOG"
while [ "$1" != -- ]; do shift; done
shift
SUDO_USER=ros RBM_SYSTEMCTL="$FAKE_SYSTEMCTL" exec "$@"
"#;

const TALKER: &str =
    "[[service]]\nname = \"talker\"\ncommand = \"ros2 run demo_nodes_cpp talker\"\n";

const NEEDS_ROOT: &str = "`rbm install` changes system services, which needs root";

/// A machine for the tests: a workspace with one service, and beside it a
/// directory with the stand-ins for `sudo` and `systemctl`.
struct Machine {
    /// Keeps the files of the machine in place.
    _temp: tempfile::TempDir,
    workspace: PathBuf,
    /// The config of the workspace.
    config: PathBuf,
    bin: PathBuf,
    /// With `script` alone on it: the `PATH` of a machine without systemd.
    tools: PathBuf,
    /// The `systemctl` the run as root gets.
    systemctl: PathBuf,
    /// What `sudo` was asked, when it was.
    asked: PathBuf,
}

impl Machine {
    /// A machine with the service `talker`, in the directory of its file.
    fn new() -> Self {
        Machine::with(TALKER)
    }

    fn with(text: &str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().join("ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let config = workspace.join("rbm.toml");
        std::fs::write(&config, text).unwrap();
        let bin = temp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("sudo"), SUDO).unwrap();
        std::fs::set_permissions(bin.join("sudo"), std::fs::Permissions::from_mode(0o755)).unwrap();
        support::fake_systemctl(temp.path(), &temp.path().join("systemctl.log"));
        let tools = temp.path().join("tools");
        std::fs::create_dir_all(&tools).unwrap();
        std::os::unix::fs::symlink(
            support::which("script").expect("script is installed"),
            tools.join("script"),
        )
        .unwrap();
        let systemctl = temp.path().join("systemctl");
        let asked = temp.path().join("sudo.log");
        Self {
            _temp: temp,
            workspace,
            config,
            bin,
            tools,
            systemctl,
            asked,
        }
    }

    /// The config of the workspace, as the tests name it on the command line.
    fn config(&self) -> &str {
        self.config.to_str().unwrap()
    }

    /// A dry run of `install` on the workspace, each word as it was typed.
    fn command(&self) -> [&str; 4] {
        ["--config", self.config(), "install", "--dry-run"]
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
    /// controls the command, where `sudo` asks for the password itself.
    fn on_a_terminal(&self, path: &str, sudo_user: Option<&str>, arguments: &[&str]) -> String {
        support::on_a_terminal(
            &self.workspace,
            &self.environment(path, sudo_user),
            arguments,
            None,
            &[],
        )
    }

    /// What the terminal showed when `arguments` ran under a pseudo-terminal
    /// that controls nothing, as a tool gives a command: there `sudo` has no
    /// `/dev/tty` to ask on.
    fn on_a_pty(&self, path: &str, arguments: &[&str]) -> String {
        support::on_a_pty_without_a_terminal(
            &self.workspace,
            &self.environment(path, None),
            arguments,
        )
    }

    /// What a run from a script printed, with no terminal at all, with
    /// `variables` added to its environment.
    fn without_a_terminal(
        &self,
        path: &str,
        variables: &[(&str, &str)],
        arguments: &[&str],
    ) -> Output {
        support::program()
            .envs(self.environment(path, None))
            .envs(variables.iter().copied())
            .args(arguments)
            .current_dir(&self.workspace)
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

#[test]
fn from_a_terminal_the_command_runs_again_through_sudo() {
    let machine = Machine::new();
    let shown = machine.on_a_terminal(&machine.path(), None, &machine.command());
    assert!(
        shown.contains(&format!(
            "note: {NEEDS_ROOT}: running it again through sudo"
        )),
        "{shown}"
    );
    assert!(
        shown.contains("Planned") && shown.contains("talker.service"),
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
    let machine = Machine::new();
    let shown = machine.on_a_pty(&machine.path(), &machine.command());
    assert!(shown.contains("running it again through sudo"), "{shown}");
    assert!(
        shown.contains("Planned") && shown.contains("talker.service"),
        "{shown}"
    );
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
    let machine = Machine::new();
    let output = machine.without_a_terminal(
        &machine.path(),
        &[("SUDO_ASKPASS", "/bin/true")],
        &machine.command(),
    );
    assert_eq!(Some(0), output.status.code(), "{}", text(&output));
    let text = text(&output);
    assert!(text.contains("running it again through sudo"), "{text}");
    assert!(
        text.contains("Planned") && text.contains("talker.service"),
        "{text}"
    );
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
    let machine = Machine::new();
    let output = machine.without_a_terminal(&machine.path(), &[], &machine.command());
    assert_eq!(Some(101), output.status.code());
    let stderr = support::stderr(&output);
    assert!(
        stderr.contains(NEEDS_ROOT) && stderr.contains("rerun it with sudo"),
        "{stderr}"
    );
    assert!(!machine.sudo_was_asked());
}

#[test]
fn where_sudo_was_used_already_it_is_refused() {
    let machine = Machine::new();
    let shown = machine.on_a_terminal(&machine.path(), Some("ros"), &machine.command());
    assert!(shown.contains(&format!("error: {NEEDS_ROOT}")), "{shown}");
    assert!(!machine.sudo_was_asked());
}

#[test]
fn where_there_is_no_systemd_no_password_is_asked() {
    let machine = Machine::new();
    // The `PATH` has `sudo`, and no `systemctl`.
    let path = format!("{}:{}", machine.bin.display(), machine.tools.display());
    let shown = machine.on_a_terminal(&path, None, &machine.command());
    assert!(shown.contains(&format!("error: {NEEDS_ROOT}")), "{shown}");
    assert!(!machine.sudo_was_asked());
}

#[test]
fn a_wrong_name_is_told_without_a_password_being_asked_for() {
    let machine = Machine::new();
    for (verb, flags) in [
        ("install", ["--dry-run"].as_slice()),
        ("stop", [].as_slice()),
    ] {
        let mut words = vec!["--config", machine.config(), verb, "drivr"];
        words.extend(flags);
        let shown = machine.on_a_terminal(&machine.path(), None, &words);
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
fn a_service_without_its_directory_is_told_without_a_password_being_asked_for() {
    let machine = Machine::with(&format!(
        "{TALKER}[[service]]\nname = \"lost\"\ncommand = \"ros2 run demo_nodes_cpp talker\"\ndir = \"nowhere\"\n"
    ));
    let shown = machine.on_a_terminal(&machine.path(), None, &machine.command());
    assert!(
        shown.contains("error: the directory of lost.service is not a directory"),
        "{shown}"
    );
    assert!(
        shown.contains("fix `dir` in the config, or create the directory"),
        "{shown}"
    );
    assert!(!shown.contains("needs root"), "{shown}");
    assert!(!machine.sudo_was_asked());
}

#[test]
fn add_with_update_asks_for_root_before_the_wizard() {
    let machine = Machine::new();
    let output = support::rbm_run(&machine.workspace, &["add", "-u"]);
    assert_eq!(Some(101), output.status.code());
    let stderr = support::stderr(&output);
    assert!(
        stderr.contains("`rbm add -u` changes system services, which needs root"),
        "{stderr}"
    );
    assert!(!stderr.contains("Discovering"), "{stderr}");
}
