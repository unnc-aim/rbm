//! The password for the journal: where this user may not read the journal of
//! the machine, `rbm logs` and `rbm status --long` ask for root as the
//! commands that change services do, and the note before the password says
//! how it is spared for good, once. The journal is the machine's own, which
//! no test can make: these are driven where there is one that this user may
//! not read, and wait elsewhere, as they do under root, where nobody is
//! asked. A stand-in for `sudo` writes down what it was asked to run.

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

/// What stands in for `sudo`: it writes down what it was asked, then runs
/// the command again after `sudo` has noted who asked, which makes rbm see
/// that root was asked for already.
const SUDO: &str = r#"#!/bin/sh
printf '%s\n' "$@" > "$FAKE_SUDO_LOG"
while [ "$1" != -- ]; do shift; done
shift
SUDO_USER=ros exec "$@"
"#;

/// What stands in for `journalctl`: the one entry it prints, as the journal
/// gives it to `rbm logs`, and the status it exits with, which `rbm logs`
/// passes on.
const JOURNALCTL: &str = "#!/bin/sh\necho '{\"__REALTIME_TIMESTAMP\":\"1798500000000000\",\"PRIORITY\":\"6\",\"_SYSTEMD_UNIT\":\"talker.service\",\"MESSAGE\":\"from the journal\"}'\nexit 3\n";

/// What is said before the password for the journal.
const ELEVATING: &str = "note: needs root to read the journal, elevating";

/// A machine for the tests: a workspace with one service, and beside it a
/// directory with the stand-ins for `sudo`, `journalctl` and `systemctl` on
/// the `PATH`, whatever the machine has.
struct Machine {
    /// Keeps the files of the machine in place.
    _temp: tempfile::TempDir,
    workspace: PathBuf,
    /// The config of the workspace.
    config: PathBuf,
    bin: PathBuf,
    /// What `sudo` was asked, when it was.
    asked: PathBuf,
}

impl Machine {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().join("ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let config = workspace.join("rbm.toml");
        std::fs::write(
            &config,
            format!(
                "[systemd]\nunit_dir = \"{}\"\n\n[[services]]\nname = \"talker\"\ncommand = \"a\"\n",
                temp.path().join("units").display()
            ),
        )
        .unwrap();
        let bin = temp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        for (name, text) in [("sudo", SUDO), ("journalctl", JOURNALCTL)] {
            std::fs::write(bin.join(name), text).unwrap();
            std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        support::fake_systemctl(&bin, &temp.path().join("systemctl.log"));
        let asked = temp.path().join("sudo.log");
        Self {
            _temp: temp,
            workspace,
            config,
            bin,
            asked,
        }
    }

    /// The workspace's config as the command line names it.
    fn config(&self) -> &str {
        self.config.to_str().unwrap()
    }

    /// Whether `sudo` was asked at all.
    fn sudo_was_asked(&self) -> bool {
        self.asked.exists()
    }

    /// What the terminal showed when `arguments` ran there, a terminal that
    /// controls the command, as the one a person types at does.
    fn on_a_terminal(&self, arguments: &[&str]) -> String {
        let path = std::env::var("PATH").unwrap_or_default();
        let path = format!("{}:{path}", self.bin.display());
        let asked = self.asked.to_str().unwrap();
        support::on_a_terminal(
            &self.workspace,
            &[("PATH", &path), ("FAKE_SUDO_LOG", asked)],
            arguments,
            None,
            &[],
        )
    }

    /// What a run from a script printed.
    fn without_a_terminal(&self, arguments: &[&str]) -> Output {
        let path = std::env::var("PATH").unwrap_or_default();
        let path = format!("{}:{path}", self.bin.display());
        let asked = self.asked.to_str().unwrap();
        support::program()
            .env("PATH", path)
            .env("FAKE_SUDO_LOG", asked)
            .args(arguments)
            .current_dir(&self.workspace)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }
}

/// Whether this user is in `group` as a new login would have it, by what
/// `id` says of the groups of the account.
fn in_group(group: &str) -> bool {
    let said = Command::new("id").arg("-nG").output().unwrap();
    String::from_utf8_lossy(&said.stdout)
        .split_whitespace()
        .any(|name| name == group)
}

fn user() -> String {
    String::from_utf8_lossy(&Command::new("id").arg("-un").output().unwrap().stdout)
        .trim()
        .to_string()
}

#[test]
fn the_journal_password_says_how_it_is_spared_for_good() {
    // Root reads the journal, and asks nobody.
    if uzers::get_effective_uid() == 0 {
        return;
    }
    let machine = Machine::new();
    let logs = ["--config", machine.config(), "logs", "--recent"];
    let shown = machine.on_a_terminal(&logs);
    if !machine.sudo_was_asked() {
        // This user may read the journal of this machine, or there is none:
        // nothing is asked for, and the journal is read as whoever runs.
        assert!(shown.contains("from the journal"), "{shown}");
        eprintln!("waited: the journal of this machine is read without a password");
        return;
    }
    // The two notes come before the password, and the second only where
    // this user is not in the group that reads the journal already.
    assert!(shown.contains(ELEVATING), "{shown}");
    let spared = format!(
        "note: `sudo usermod -aG systemd-journal {}` spares this password from the next login on",
        user()
    );
    assert_eq!(
        in_group("systemd-journal"),
        !shown.contains(&spared),
        "{shown}"
    );
    // The password is asked for once what needs no root is done: a service
    // that is not there is told without it.
    std::fs::remove_file(&machine.asked).unwrap();
    let shown = machine.on_a_terminal(&["--config", machine.config(), "logs", "--recent", "nope"]);
    assert!(shown.contains("there is no service 'nope'"), "{shown}");
    assert!(!machine.sudo_was_asked(), "{shown}");
    // From a script, where nobody could answer: refused, with the group as the way out.
    let refused = machine.without_a_terminal(&logs);
    assert_eq!(Some(101), refused.status.code());
    let stderr = support::stderr(&refused);
    assert!(
        stderr.contains("reads the journal of the machine, which needs root")
            && stderr.contains("join the group `systemd-journal`"),
        "{stderr}"
    );
    assert!(!machine.sudo_was_asked(), "{stderr}");
}
