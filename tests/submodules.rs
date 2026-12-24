//! A registered submodule that is not there, or whose file cannot be read,
//! is only warned about: every command goes on with the workspaces that are.

mod support;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A workspace that registers three below it: one that is there, two
/// directories down, one that never existed, and one whose file is broken.
/// Returns its directory, the directory of the unit files, and the log of
/// what a stand-in for `systemctl` was asked.
fn workspace() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().join("ws");
    let units = temp.path().join("units");
    for directory in [workspace.join("src/driver_ws"), workspace.join("broken")] {
        std::fs::create_dir_all(&directory).unwrap();
    }
    std::fs::write(
        workspace.join("rbm.toml"),
        format!(
            "submodules = [\"src/driver_ws\", \"nowhere/deep\", \"broken\"]\n\n[systemd]\nunit_dir = \"{}\"\n\n[[services]]\nname = \"base\"\ncommand = \"a\"\n",
            units.display()
        ),
    )
    .unwrap();
    // Each file says where its own units go.
    std::fs::write(
        workspace.join("src/driver_ws/rbm.toml"),
        format!(
            "[systemd]\nunit_dir = \"{}\"\n\n[[services]]\nname = \"driver\"\ncommand = \"b\"\n",
            units.display()
        ),
    )
    .unwrap();
    std::fs::write(workspace.join("broken/rbm.toml"), "submodules = [\n").unwrap();

    let log = temp.path().join("systemctl.log");
    support::fake_systemctl(temp.path(), &log);
    (temp, workspace, units, log)
}

/// `rbm` in `directory`, with the stand-in for `systemctl` when `systemctl`
/// is given: the commands that need root then run as whoever runs the test.
fn run(directory: &Path, systemctl: Option<&Path>, arguments: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rbm"));
    command
        .args(arguments)
        .current_dir(directory)
        .stdin(std::process::Stdio::null());
    if let Some(systemctl) = systemctl {
        command.env("RBM_SYSTEMCTL", systemctl);
    }
    command.output().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The warnings about the two that cannot be used, in the order they are
/// registered.
fn warnings(workspace: &Path) -> String {
    let broken = workspace.join("broken/rbm.toml").display().to_string();
    format!(
        "warning: submodule `nowhere/deep` has no rbm.toml in {}\n\
         warning: submodule `broken` was skipped: {broken}:1:15: unclosed array, expected `]`\n",
        workspace.join("nowhere/deep").display()
    )
}

#[test]
fn a_registered_submodule_that_is_not_there_is_only_a_warning() {
    let (temp, workspace, _units, _log) = workspace();
    let systemctl = temp.path().join("systemctl");

    let listed = run(&workspace, None, &["list"]);
    assert!(listed.status.success(), "{}", stderr(&listed));
    assert_eq!("base.service\ndriver.service\n", stdout(&listed));
    assert_eq!(warnings(&workspace), stderr(&listed));

    // The stand-in for `systemctl` answers for it, so that this also runs on
    // a machine without systemd; nothing is installed, so all is inactive.
    let status = run(&workspace, Some(&systemctl), &["status"]);
    assert!(status.status.success(), "{}", stderr(&status));
    assert!(
        stdout(&status).starts_with("Services: 2, Active: 0, Inactive: 2, Failed: 0\n"),
        "{}",
        stdout(&status)
    );
    assert_eq!(warnings(&workspace), stderr(&status));

    // From inside the one that is there: its own first, the rest after the
    // divider, and the same warnings.
    let inside = workspace.join("src/driver_ws/src");
    std::fs::create_dir_all(&inside).unwrap();
    let listed = run(&inside, None, &["list"]);
    assert!(listed.status.success(), "{}", stderr(&listed));
    assert_eq!(
        "driver.service\n--------------------------------------------------------\nbase.service\n",
        stdout(&listed)
    );
    assert_eq!(warnings(&workspace), stderr(&listed));
}

#[test]
fn the_commands_go_on_with_the_workspaces_that_are_there() {
    let (temp, workspace, units, log) = workspace();
    let systemctl = temp.path().join("systemctl");

    let applied = run(&workspace, Some(&systemctl), &["apply", "--force"]);
    assert!(applied.status.success(), "{}", text_of(&applied));
    assert!(
        stderr(&applied).starts_with(&warnings(&workspace)),
        "{}",
        stderr(&applied)
    );
    assert!(
        std::fs::read_to_string(&log)
            .unwrap()
            .ends_with("enable --now -- base.service driver.service\n"),
        "{}",
        std::fs::read_to_string(&log).unwrap()
    );
    assert!(units.join("base.service").is_file());
    assert!(units.join("driver.service").is_file());

    // One of them by name, wherever it is declared.
    std::fs::write(&log, "").unwrap();
    let started = run(&workspace, Some(&systemctl), &["start", "driver"]);
    assert!(started.status.success(), "{}", text_of(&started));
    assert_eq!(
        "start -- driver.service\n",
        std::fs::read_to_string(&log).unwrap()
    );

    let updated = run(&workspace, Some(&systemctl), &["update"]);
    assert!(updated.status.success(), "{}", text_of(&updated));

    let removed = run(&workspace, Some(&systemctl), &["uninstall", "--force"]);
    assert!(removed.status.success(), "{}", text_of(&removed));
    assert!(!units.join("base.service").exists());
    assert!(!units.join("driver.service").exists());
}

fn text_of(output: &Output) -> String {
    format!("{}{}", stdout(output), stderr(output))
}

#[test]
fn completion_offers_what_is_there() {
    let (_temp, workspace, _units, _log) = workspace();

    let offered = Command::new(env!("CARGO_BIN_EXE_rbm"))
        .args(["--", "rbm", "start", "d"])
        .env("RBM_COMPLETE", "bash")
        .current_dir(&workspace)
        .output()
        .unwrap();
    assert!(offered.status.success(), "{}", text_of(&offered));
    assert_eq!("driver", stdout(&offered));
}

#[test]
fn a_service_of_one_that_is_not_there_is_still_not_found() {
    let (_temp, workspace, _units, _log) = workspace();

    let named = run(&workspace, None, &["status", "ghost"]);
    assert_eq!(Some(101), named.status.code());
    assert!(
        stderr(&named).starts_with(&warnings(&workspace)),
        "{}",
        stderr(&named)
    );
    assert!(
        stderr(&named).contains("the services are: base, driver"),
        "{}",
        stderr(&named)
    );
}
