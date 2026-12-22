//! A command that needs root, run from a terminal without `sudo`, asks for
//! the password itself: it runs again through `sudo` with the same arguments.
//! A stand-in for `sudo` writes down what it was asked to run, and runs it
//! with the stand-in for `systemctl`, as root would have the real one. Without
//! a terminal, without systemd, or where `sudo` was used already, the command
//! is refused as before.

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Stdio;

/// What stands in for `sudo`: it writes down what it was asked to run, then
/// runs it as root would, after `sudo` has noted who asked.
const SUDO: &str = r#"#!/bin/sh
printf '%s\n' "$@" > "$FAKE_SUDO_LOG"
shift
SUDO_USER=ros RBM_SYSTEMCTL="$FAKE_SYSTEMCTL" exec "$@"
"#;

const NEEDS_ROOT: &str = "`rbm install` changes system services, which needs root";

/// A machine for the tests: a workspace with one service, and beside it a
/// directory with the stand-ins for `sudo` and `systemctl`.
struct Machine {
    /// Keeps the files of the machine in place.
    _temp: tempfile::TempDir,
    workspace: PathBuf,
    bin: PathBuf,
    /// With `script` alone on it: the `PATH` of a machine without systemd.
    tools: PathBuf,
    /// The `systemctl` the run as root gets.
    systemctl: PathBuf,
    /// What `sudo` was asked to run, when it was.
    asked: PathBuf,
}

impl Machine {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().join("ws");
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::write(
            workspace.join("rbm.toml"),
            "[[service]]\nname = \"talker\"\ncommand = \"ros2 run demo_nodes_cpp talker\"\n",
        )
        .unwrap();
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
            bin,
            tools,
            systemctl,
            asked,
        }
    }

    /// A dry run of `install` on the workspace, each word as it was typed.
    fn command(&self) -> [String; 4] {
        [
            "--config".to_string(),
            self.workspace.join("rbm.toml").display().to_string(),
            "install".to_string(),
            "--dry-run".to_string(),
        ]
    }

    /// The `PATH` of this test with the stand-ins in front of it.
    fn path(&self) -> String {
        let path = std::env::var("PATH").unwrap_or_default();
        format!("{}:{path}", self.bin.display())
    }

    /// What the terminal showed when the command ran there, with `path` as its
    /// `PATH`: with no `SUDO_USER` set, or with one, as `sudo -u` leaves it.
    fn on_a_terminal(&self, path: &str, sudo_user: Option<&str>) -> String {
        let command = self.command();
        let command: [&str; 4] = std::array::from_fn(|index| command[index].as_str());
        support::on_a_terminal(
            &self.workspace,
            &[
                ("PATH", path),
                ("FAKE_SUDO_LOG", self.asked.to_str().unwrap()),
                ("FAKE_SYSTEMCTL", self.systemctl.to_str().unwrap()),
                ("SUDO_USER", sudo_user.unwrap_or("")),
            ],
            &command,
            None,
            &[],
        )
    }

    /// Whether `sudo` was asked at all.
    fn sudo_was_asked(&self) -> bool {
        self.asked.exists()
    }

    /// What `sudo` was asked to run, after its `--`: this program by its
    /// absolute path, then the words that were typed.
    fn what_sudo_was_asked(&self) -> Vec<String> {
        let program = std::fs::canonicalize(env!("CARGO_BIN_EXE_rbm")).unwrap();
        let asked: Vec<String> = std::fs::read_to_string(&self.asked)
            .unwrap()
            .lines()
            .map(String::from)
            .collect();
        assert_eq!("--", asked[0], "{asked:?}");
        assert_eq!(
            program,
            std::fs::canonicalize(&asked[1]).unwrap(),
            "{asked:?}"
        );
        asked[2..].to_vec()
    }
}

#[test]
fn from_a_terminal_the_command_runs_again_through_sudo() {
    let machine = Machine::new();
    let shown = machine.on_a_terminal(&machine.path(), None);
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
    assert_eq!(machine.command().to_vec(), machine.what_sudo_was_asked());
}

#[test]
fn without_a_terminal_it_is_refused() {
    let machine = Machine::new();
    let output = support::program()
        .env("PATH", machine.path())
        .env_remove("SUDO_USER")
        .args(machine.command())
        .stdin(Stdio::null())
        .output()
        .unwrap();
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
    let shown = machine.on_a_terminal(&machine.path(), Some("ros"));
    assert!(shown.contains(&format!("error: {NEEDS_ROOT}")), "{shown}");
    assert!(!machine.sudo_was_asked());
}

#[test]
fn where_there_is_no_systemd_no_password_is_asked() {
    let machine = Machine::new();
    // The `PATH` has `sudo`, and no `systemctl`.
    let path = format!("{}:{}", machine.bin.display(), machine.tools.display());
    let shown = machine.on_a_terminal(&path, None);
    assert!(shown.contains(&format!("error: {NEEDS_ROOT}")), "{shown}");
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
