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
    // After the start, what was brought up is asked once more whether it
    // stayed up.
    assert!(
        std::fs::read_to_string(&log)
            .unwrap()
            .ends_with("enable --now -- base.service driver.service\nshow --no-pager --property=Id,LoadState,ActiveState,SubState,UnitFileState,Description,NRestarts,ActiveEnterTimestampMonotonic,Result,ExecMainCode,ExecMainStatus -- base.service driver.service\n"),
        "{}",
        std::fs::read_to_string(&log).unwrap()
    );
    assert!(units.join("base.service").is_file());
    assert!(units.join("driver.service").is_file());

    // One of them by name, wherever it is declared. What systemd knows is
    // asked first, as everywhere a service may be as asked already.
    std::fs::write(&log, "").unwrap();
    let started = run(&workspace, Some(&systemctl), &["start", "driver"]);
    assert!(started.status.success(), "{}", text_of(&started));
    assert_eq!(
        "show --no-pager --property=Id,LoadState,ActiveState,SubState,UnitFileState,Description,NRestarts,ActiveEnterTimestampMonotonic,Result,ExecMainCode,ExecMainStatus -- driver.service\nstart -- driver.service\n",
        std::fs::read_to_string(&log).unwrap()
    );

    // Applied again over the whole workspace: each file is in place, and
    // nothing is asked of root.
    let applied = run(&workspace, Some(&systemctl), &["apply"]);
    assert!(applied.status.success(), "{}", text_of(&applied));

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

/// A stand-in for `systemctl` that answers `show` for `base.service` alone:
/// it runs, and is enabled on boot. Of the rest it says nothing, as of a unit
/// that is not loaded.
fn answering_systemctl(temp: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let path = temp.join("answering");
    std::fs::write(
        &path,
        r#"#!/bin/sh
[ "$1" = show ] || exit 0
for unit in "$@"; do
  case "$unit" in
    base.service)
      printf 'Id=base.service\nDescription=Base unit\nLoadState=loaded\nActiveState=active\nSubState=running\nUnitFileState=enabled\n\n'
      ;;
  esac
done
"#,
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn status_says_what_the_services_do_as_json() {
    let (temp, workspace, _units, _log) = workspace();
    let systemctl = answering_systemctl(temp.path());

    let status = run(&workspace, Some(&systemctl), &["status", "--json"]);
    assert!(status.status.success(), "{}", stderr(&status));
    // What is wrong with the family is still said, on stderr, out of the way.
    assert_eq!(warnings(&workspace), stderr(&status));
    let broken = workspace.join("broken/rbm.toml").display().to_string();
    let driver = workspace.join("src/driver_ws").display().to_string();
    let ws = workspace.display();
    assert_eq!(
        format!(
            r#"{{
  "summary": {{
    "services": 2,
    "active": 1,
    "inactive": 1,
    "failed": 0,
    "restarting": 0,
    "changing": 0
  }},
  "workspace": "{ws}",
  "services": [
    {{
      "name": "base",
      "unit": "base.service",
      "from": "{ws}/rbm.toml",
      "description": null,
      "command": "a",
      "state": "active",
      "sub_state": "running",
      "active_state": "active",
      "load_state": "loaded",
      "unit_file_state": "enabled",
      "active_for_seconds": null,
      "restarts": null,
      "result": null,
      "exit": null,
      "start": "auto",
      "stop": "auto",
      "enable": true,
      "requires": [],
      "health": null,
      "hint": null
    }},
    {{
      "name": "driver",
      "unit": "driver.service",
      "from": "{driver}/rbm.toml",
      "description": null,
      "command": "b",
      "state": "missing",
      "sub_state": null,
      "active_state": null,
      "load_state": null,
      "unit_file_state": null,
      "active_for_seconds": null,
      "restarts": null,
      "result": null,
      "exit": null,
      "start": "auto",
      "stop": "auto",
      "enable": true,
      "requires": [],
      "health": null,
      "hint": "run `rbm apply`"
    }}
  ],
  "workspaces": [
    {{
      "directory": "{ws}",
      "file": "{ws}/rbm.toml",
      "own": true,
      "submodules": [
        {{
          "path": "src/driver_ws",
          "directory": "{driver}",
          "state": "workspace"
        }},
        {{
          "path": "nowhere/deep",
          "directory": "{ws}/nowhere/deep",
          "state": "missing"
        }},
        {{
          "path": "broken",
          "directory": "{ws}/broken",
          "state": "unreadable",
          "error": "{broken}:1:15: unclosed array, expected `]`"
        }}
      ]
    }},
    {{
      "directory": "{driver}",
      "file": "{driver}/rbm.toml",
      "own": false,
      "submodules": []
    }}
  ]
}}
"#
        ),
        stdout(&status)
    );

    // From inside the one below: it is the workspace now, and the rest of the
    // family follows it.
    let inside = workspace.join("src/driver_ws/src");
    std::fs::create_dir_all(&inside).unwrap();
    let status = run(&inside, Some(&systemctl), &["status", "--json"]);
    assert!(status.status.success(), "{}", stderr(&status));
    let shown = stdout(&status);
    assert!(
        shown.contains(&format!("\"workspace\": \"{driver}\",")),
        "{shown}"
    );
    assert!(
        shown.contains(&format!(
            "\"directory\": \"{ws}\",\n      \"file\": \"{ws}/rbm.toml\",\n      \"own\": false,"
        )),
        "{shown}"
    );

    // The full `systemctl status` is for a terminal: the two do not go together.
    let refused = run(
        &workspace,
        Some(&systemctl),
        &["status", "--json", "--long"],
    );
    assert_eq!(Some(2), refused.status.code());
    assert!(
        stderr(&refused).contains("cannot be used with"),
        "{}",
        stderr(&refused)
    );

    // Every unit of rbm's on the machine: what systemd says of each, and the
    // file it came from. Whatever the machine has of its own comes with it,
    // so only this one is looked for.
    let units = temp.path().join("units");
    std::fs::create_dir_all(&units).unwrap();
    std::fs::write(
        units.join("base.service"),
        "[Unit]\nDescription=Base unit\n\n# Managed by rbm from /gone/rbm.toml\n",
    )
    .unwrap();
    let machine = run(
        &workspace,
        Some(&systemctl),
        &["status", "--json", "--machine"],
    );
    assert!(machine.status.success(), "{}", stderr(&machine));
    let shown = stdout(&machine);
    let base = "\"from\": \"/gone/rbm.toml\",\n      \"description\": \"Base unit\",\n      \"command\": null,\n      \"state\": \"active\",\n      \"sub_state\": \"running\",\n      \"active_state\": \"active\",\n      \"load_state\": \"loaded\",\n      \"unit_file_state\": \"enabled\",\n      \"active_for_seconds\": null,\n      \"restarts\": null,\n      \"result\": null,\n      \"exit\": null,\n      \"start\": null,\n      \"stop\": null,\n      \"enable\": null,\n      \"requires\": null,\n      \"health\": null,\n      \"hint\": null\n";
    assert!(shown.contains(base), "{base}\n{shown}");
    assert!(!shown.contains("\"workspace\":"), "{shown}");
    assert!(!shown.contains("\"workspaces\":"), "{shown}");
}

#[test]
fn submodule_status_says_what_is_registered_as_json() {
    let (_temp, workspace, _units, _log) = workspace();

    let shown = run(&workspace, None, &["submodule", "status", "--json"]);
    assert!(shown.status.success(), "{}", stderr(&shown));
    let ws = workspace.display().to_string();
    let driver = workspace.join("src/driver_ws").display().to_string();
    let broken = workspace.join("broken/rbm.toml").display().to_string();
    assert_eq!(
        format!(
            r#"{{
  "workspace": "{ws}",
  "file": "{ws}/rbm.toml",
  "submodules": [
    {{
      "path": "src/driver_ws",
      "directory": "{driver}",
      "state": "workspace",
      "services": [
        "driver"
      ],
      "submodules": []
    }},
    {{
      "path": "nowhere/deep",
      "directory": "{ws}/nowhere/deep",
      "state": "missing"
    }},
    {{
      "path": "broken",
      "directory": "{ws}/broken",
      "state": "unreadable",
      "error": "{broken}:1:15: unclosed array, expected `]`"
    }}
  ]
}}
"#
        ),
        stdout(&shown)
    );
    assert_eq!("", stderr(&shown));

    // One of them by path, by the file options after the subcommand.
    let one = run(
        &workspace,
        None,
        &["submodule", "status", "--json", "src/driver_ws"],
    );
    assert!(one.status.success(), "{}", stderr(&one));
    assert_eq!(
        format!(
            r#"{{
  "workspace": "{ws}",
  "file": "{ws}/rbm.toml",
  "submodules": [
    {{
      "path": "src/driver_ws",
      "directory": "{driver}",
      "state": "workspace",
      "services": [
        "driver"
      ],
      "submodules": []
    }}
  ]
}}
"#
        ),
        stdout(&one)
    );
}

/// [`run`], with what rbm counts of health checks kept under `cache`.
fn run_keeping(directory: &Path, systemctl: &Path, cache: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rbm"))
        .args(arguments)
        .current_dir(directory)
        .env("RBM_SYSTEMCTL", systemctl)
        .env("XDG_CACHE_HOME", cache)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn status_says_where_the_checks_of_a_service_stand() {
    let (temp, workspace, _units, _log) = workspace();
    let systemctl = answering_systemctl(temp.path());
    let file = workspace.join("rbm.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(
        &file,
        text.replacen(
            "[[services]]\nname = \"base\"\ncommand = \"a\"\n",
            "[[services]]\nname = \"base\"\ncommand = \"a\"\n[services.health]\ninterval_sec = 1\nretries = 1\n[[services.health.checks]]\ncommand = \"exit 3\"\n",
            1,
        ),
    )
    .unwrap();
    let cache = temp.path().join("cache");

    let status = run_keeping(&workspace, &systemctl, &cache, &["status"]);
    assert!(status.status.success(), "{}", stderr(&status));
    // The column is there for every service, and says where the checks stand.
    let shown = stdout(&status);
    assert!(
        shown.contains("UNHEALTHY")
            && shown.contains(
                "1 of 1 checks fail: command `exit 3` exited with status 3 · rbm logs base"
            ),
        "{shown}"
    );
    let driver = shown
        .lines()
        .find(|line| line.contains("driver.service"))
        .unwrap_or_default();
    assert!(driver.contains(" -  -  "), "no checks, so a dash: {driver}");

    let json = run_keeping(&workspace, &systemctl, &cache, &["status", "--json"]);
    assert!(json.status.success(), "{}", stderr(&json));
    let json = stdout(&json);
    assert!(
        json.contains(
            "\"health\": {\n        \"status\": \"unhealthy\",\n        \"failing\": [\n          \"command `exit 3` exited with status 3\"\n        ],\n        \"failures\": 1\n      },"
        ) && json.contains("\"requires\": [],\n      \"health\": null,"),
        "{json}"
    );
}
