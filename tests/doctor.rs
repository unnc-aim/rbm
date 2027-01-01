//! `rbm doctor` on a workspace: what it says of a script that is not there, of
//! a tree that is not built, of a command that is not found after sourcing,
//! of unit files in place and missing, and of the DDS variables of the shell;
//! as text, with `--verbose`, as `--json`; and its exit code with any error.

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use support::{states_file, states_of};

/// A workspace over a stand-in for `systemctl`, with what is built and what is
/// not: `demo` is a package of its own, built, with an executable; `driver` is
/// a package of a tree below it that is not built. One service runs what is
/// built, one a package that is not installed, one a program of the machine,
/// and one sources a script that is not there. Returns the temporary
/// directory, the workspace, the directory of the unit files and the log.
fn workspace() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().join("ws");
    let units = temp.path().join("units");
    let demo = workspace.join("install/demo");
    std::fs::create_dir_all(workspace.join("src/demo")).unwrap();
    std::fs::create_dir_all(workspace.join("src/driver_ws/src/driver")).unwrap();
    std::fs::create_dir_all(demo.join("share/ament_index/resource_index/packages")).unwrap();
    std::fs::create_dir_all(demo.join("lib/demo")).unwrap();
    std::fs::write(
        workspace.join("src/demo/package.xml"),
        "<package><name>demo</name></package>\n",
    )
    .unwrap();
    std::fs::write(
        workspace.join("src/driver_ws/src/driver/package.xml"),
        "<package><name>driver</name></package>\n",
    )
    .unwrap();
    std::fs::write(
        demo.join("share/ament_index/resource_index/packages/demo"),
        "",
    )
    .unwrap();
    // The verb `ros2 run` is a package of its own, as in a ROS installation.
    std::fs::write(
        demo.join("share/ament_index/resource_index/packages/ros2run"),
        "",
    )
    .unwrap();
    std::fs::write(demo.join("lib/demo/talker"), "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(
        demo.join("lib/demo/talker"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    std::fs::write(
        workspace.join("install/setup.bash"),
        format!(
            "export AMENT_PREFIX_PATH=\"{}${{AMENT_PREFIX_PATH:+:$AMENT_PREFIX_PATH}}\"\n",
            demo.display()
        ),
    )
    .unwrap();
    std::fs::write(
        workspace.join("src/driver_ws/rbm.toml"),
        format!("[systemd]\nunit_dir = \"{}\"\n", units.display()),
    )
    .unwrap();
    std::fs::write(
        workspace.join("rbm.toml"),
        format!(
            concat!(
                "submodules = [\"src/driver_ws\"]\n\n",
                "[systemd]\nunit_dir = \"{units}\"\n\n",
                "[default]\nsource_scripts = [\"install/setup.bash\"]\nenvironment = {{ ROS_DOMAIN_ID = \"42\" }}\n\n",
                "[[services]]\nname = \"talker\"\ncommand = \"ros2 run demo talker\"\n\n",
                "[[services]]\nname = \"missing\"\ncommand = \"ros2 run absent node\"\n\n",
                "[[services]]\nname = \"plain\"\ncommand = \"true\"\n\n",
                "[[services]]\nname = \"gone\"\ncommand = \"true\"\nsource_scripts = [\"/opt/ros/humble/setup.bash\"]\n",
            ),
            units = units.display()
        ),
    )
    .unwrap();

    let log = temp.path().join("systemctl.log");
    support::fake_systemctl(temp.path(), &log);
    (temp, workspace, units, log)
}

/// `rbm` in `directory`, with the stand-in for `systemctl` and the DDS
/// variables of the shell as a terminal of this user would have them.
fn run(directory: &Path, systemctl: &Path, domain: &str, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rbm"))
        .args(arguments)
        .current_dir(directory)
        .env("RBM_SYSTEMCTL", systemctl)
        .env("ROS_DOMAIN_ID", domain)
        .env_remove("RMW_IMPLEMENTATION")
        .env_remove("ROS_LOCALHOST_ONLY")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn doctor_names_what_is_wrong_and_fails_with_it() {
    let (temp, workspace, _units, _log) = workspace();
    let systemctl = temp.path().join("systemctl");
    let ws = workspace.display().to_string();

    let shown = run(&workspace, &systemctl, "7", &["doctor"]);
    assert_eq!(
        Some(101),
        shown.status.code(),
        "{}{}",
        stdout(&shown),
        stderr(&shown)
    );
    // Progress goes to the terminal, the report to stdout.
    assert!(
        stderr(&shown).contains(&format!("Checking {ws}/rbm.toml and this machine")),
        "{}",
        stderr(&shown)
    );
    let report = stdout(&shown);
    for line in [
        "     [     ok] systemd is running\n",
        "     [  error] source script /opt/ros/humble/setup.bash does not exist\n",
        &format!("     [warning] {ws}/src/driver_ws is not built\n"),
        "               help: run `rbm build`\n",
        "     [  error] 2 of 3 commands found after sourcing; not found: ros2 run absent node (package `absent` is not installed)\n",
        "     [  error] talker.service is not installed: its unit file is missing\n",
        "     [  error] missing.service is not installed: its unit file is missing\n",
        "     [  error] plain.service is not installed: its unit file is missing\n",
        "     [warning] this shell has ROS_DOMAIN_ID=7, the services get 42\n",
        "               help: run `rbm set ros2`\n",
        "    Finished ",
    ] {
        assert!(report.contains(line), "{line} missing from:\n{report}");
    }
    // Each line of the report lines up.
    assert!(
        report
            .lines()
            .all(|line| line.starts_with("    ") || line.starts_with(' ')),
        "{report}"
    );
    assert!(
        report.contains("    Finished 11 checks: 3 ok, 2 warnings, 6 errors\n"),
        "{report}"
    );

    // What was looked at is said with `--verbose`.
    let verbose = run(&workspace, &systemctl, "7", &["doctor", "--verbose"]);
    assert_eq!(Some(101), verbose.status.code());
    assert!(
        stdout(&verbose).contains("looked at the stand-in for systemctl, not PID 1"),
        "{}",
        stdout(&verbose)
    );

    // The same as one document, with the exit code.
    let json = run(&workspace, &systemctl, "7", &["doctor", "--json"]);
    assert_eq!(Some(101), json.status.code());
    let document = stdout(&json);
    assert!(
        document.starts_with("{\n  \"summary\": {\n    \"checks\": "),
        "{document}"
    );
    assert!(document.contains("    \"errors\": 6\n"), "{document}");
    for check in [
        "\"name\": \"manager\",\n      \"status\": \"ok\",\n      \"message\": \"systemd is running\",\n      \"help\": null",
        "\"name\": \"gone.service\",\n      \"status\": \"error\",\n      \"message\": \"gone.service is not installed: its unit file is missing\",\n      \"help\": \"run `rbm apply`\"",
    ] {
        assert!(
            document.contains(check),
            "{check} missing from:\n{document}"
        );
    }
    assert!(document.ends_with("}\n"), "{document}");
    assert!(!stderr(&json).contains("Checking"), "{}", stderr(&json));

    // A script that is there but fails to source is what the commands of its
    // services name, rather than their programs not being on the PATH.
    std::fs::write(workspace.join("broken.bash"), "false\n").unwrap();
    let text = std::fs::read_to_string(workspace.join("rbm.toml"))
        .unwrap()
        .replace(
            "source_scripts = [\"/opt/ros/humble/setup.bash\"]",
            "source_scripts = [\"broken.bash\"]",
        );
    std::fs::write(workspace.join("rbm.toml"), text).unwrap();
    let broken = run(&workspace, &systemctl, "7", &["doctor"]);
    assert!(
        stdout(&broken).contains("; true (sourcing the scripts failed (exit 1))"),
        "{}",
        stdout(&broken)
    );
    assert!(
        !stdout(&broken).contains("on the PATH"),
        "{}",
        stdout(&broken)
    );
}

#[test]
fn doctor_is_silent_once_everything_is_in_place() {
    let (temp, workspace, units, log) = workspace();
    let systemctl = temp.path().join("systemctl");

    // The file loses what was wrong, the tree below is built, and everything
    // is applied: the manager says every service is up as its file wants it.
    let text = std::fs::read_to_string(workspace.join("rbm.toml"))
        .unwrap()
        .replace("\n[[services]]\nname = \"missing\"\ncommand = \"ros2 run absent node\"\n", "")
        .replace("\n[[services]]\nname = \"gone\"\ncommand = \"true\"\nsource_scripts = [\"/opt/ros/humble/setup.bash\"]\n", "");
    std::fs::write(workspace.join("rbm.toml"), text).unwrap();
    std::fs::create_dir_all(workspace.join("src/driver_ws/install")).unwrap();
    std::fs::write(
        workspace.join("src/driver_ws/install/setup.bash"),
        "# built\n",
    )
    .unwrap();
    let applied = run(&workspace, &systemctl, "42", &["apply", "--force"]);
    assert!(
        applied.status.success(),
        "{}{}",
        stdout(&applied),
        stderr(&applied)
    );
    assert!(
        units.join("talker.service").is_file(),
        "{}",
        units.display()
    );
    std::fs::write(
        states_file(&log),
        states_of(&[
            ("talker.service", "active", "enabled"),
            ("plain.service", "active", "enabled"),
        ]),
    )
    .unwrap();
    std::fs::write(&log, "").unwrap();

    let shown = run(&workspace, &systemctl, "42", &["doctor"]);
    assert_eq!(
        Some(0),
        shown.status.code(),
        "{}{}",
        stdout(&shown),
        stderr(&shown)
    );
    let report = stdout(&shown);
    assert!(!report.contains("[  error]"), "{report}");
    assert!(
        !report.contains("[warning] ROS_DOMAIN_ID")
            && !report.contains("this shell has ROS_DOMAIN_ID"),
        "{report}"
    );
    for line in [
        "     [     ok] 2 of 2 commands found after sourcing\n",
        "     [     ok] 2 of 2 unit files in place and as their files describe them\n",
    ] {
        assert!(report.contains(line), "{line} missing from:\n{report}");
    }
    // The stand-in was asked what it knows, and asked to change nothing.
    let calls = std::fs::read_to_string(&log).unwrap();
    assert!(calls.contains("show --no-pager --property=Id,LoadState,ActiveState,SubState,UnitFileState,Description,NRestarts,ActiveEnterTimestampMonotonic,Result,ExecMainCode,ExecMainStatus -- "), "{calls}");
    assert!(
        !calls.contains("enable --now") && !calls.contains("daemon-reload"),
        "{calls}"
    );

    // A service that is down is said, as its file wants it up.
    std::fs::write(
        states_file(&log),
        states_of(&[
            ("talker.service", "failed", "enabled"),
            ("plain.service", "active", "enabled"),
        ]),
    )
    .unwrap();
    let shown = run(&workspace, &systemctl, "42", &["doctor"]);
    assert_eq!(Some(101), shown.status.code());
    let report = stdout(&shown);
    assert!(
        report.contains("     [  error] talker.service has failed\n               help: `rbm logs talker` says why\n"),
        "{report}"
    );
}

#[test]
fn doctor_without_a_file_checks_the_machine_alone() {
    let temp = tempfile::tempdir().unwrap();
    let systemctl = temp.path().join("systemctl");
    let log = temp.path().join("systemctl.log");
    support::fake_systemctl(temp.path(), &log);
    let elsewhere = temp.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();

    let shown = run(&elsewhere, &systemctl, "0", &["doctor"]);
    assert_eq!(
        Some(0),
        shown.status.code(),
        "{}{}",
        stdout(&shown),
        stderr(&shown)
    );
    assert!(
        stderr(&shown).contains("Checking this machine"),
        "{}",
        stderr(&shown)
    );
    let report = stdout(&shown);
    assert!(
        report.contains("     [warning] no rbm.toml here\n               help: run `rbm init`\n"),
        "{report}"
    );
    assert!(
        !report.contains("unit file") && !report.contains("commands found"),
        "{report}"
    );
    assert!(report.contains("    Finished 3 checks: "), "{report}");

    // A file named on the command line that is not there is refused, as by every command.
    let named = run(
        &elsewhere,
        &systemctl,
        "0",
        &["doctor", "--config", "nowhere.toml"],
    );
    assert_eq!(Some(101), named.status.code());
    assert!(
        stderr(&named).contains("there is no config at "),
        "{}",
        stderr(&named)
    );
}

#[test]
fn doctor_names_a_service_whose_checks_fail() {
    let (temp, workspace, _units, log) = workspace();
    let systemctl = temp.path().join("systemctl");
    // One service, up as its file wants it, with a check that fails.
    let text = std::fs::read_to_string(workspace.join("rbm.toml"))
        .unwrap()
        .replace(
            "[[services]]\nname = \"plain\"\ncommand = \"true\"\n",
            "[[services]]\nname = \"plain\"\ncommand = \"true\"\nhealthcheck.interval = \"1s\"\nhealthcheck.retries = 1\nhealthcheck.test = [\"CMD-SHELL\", \"exit 3\"]\n",
        );
    std::fs::write(workspace.join("rbm.toml"), text).unwrap();
    std::fs::write(
        states_file(&log),
        states_of(&[("plain.service", "active", "enabled")]),
    )
    .unwrap();
    let cache = temp.path().join("cache");

    let doctor = Command::new(env!("CARGO_BIN_EXE_rbm"))
        .args(["doctor"])
        .current_dir(&workspace)
        .env("RBM_SYSTEMCTL", &systemctl)
        .env("ROS_DOMAIN_ID", "42")
        .env("XDG_CACHE_HOME", &cache)
        .env_remove("RMW_IMPLEMENTATION")
        .env_remove("ROS_LOCALHOST_ONLY")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let said = format!("{}{}", stdout(&doctor), stderr(&doctor));
    assert_eq!(Some(101), doctor.status.code(), "{said}");
    assert!(
        said.contains(
            "[  error] plain.service is unhealthy: the check fails: command `exit 3` exited with status 3\n               help: see what it wrote with `rbm logs plain`"
        ),
        "{said}"
    );
}
