//! The checks on values, and the report: the counts, the exit code, the
//! `--json` document and the lines.

use std::path::{Path, PathBuf};

use super::checks::{self, Check, Found, Status};
use super::report;
use crate::cli::error::EXIT_FAILURE;
use crate::cli::ros::config::{Flavour, Unit, Workspace};
use crate::cli::ros::deploy::UnitState;
use crate::cli::ros::health::{self, State, Verdict};
use crate::cli::ros::inspect::distro::{Distro, Generation};
use crate::cli::test_support::captured_shell;

#[test]
fn systemd_is_found_by_the_first_process() {
    let ok = checks::init(Some("systemd"), Flavour::Systemd, false, Some("255"));
    assert_eq!(Status::Ok, ok.status);
    assert_eq!("systemd 255 is running", ok.message);
    assert!(ok.help.is_none());

    // Without a version to ask, still running.
    assert_eq!(
        "systemd is running",
        checks::init(Some("systemd"), Flavour::Systemd, false, None).message
    );

    // Another first process is an error whose help covers WSL and containers.
    let wsl = checks::init(Some("init"), Flavour::Systemd, false, None);
    assert_eq!(Status::Error, wsl.status);
    assert_eq!(
        "systemd is not running: the first process is init",
        wsl.message
    );
    let help = wsl.help.expect("what to do");
    assert!(
        help.contains("`rbm set wsl`") && help.contains("PID 1"),
        "{help}"
    );

    // A stand-in means a test: the first process is not asked.
    let test = checks::init(Some("init"), Flavour::Systemd, true, None);
    assert_eq!(Status::Ok, test.status);
    assert_eq!(
        Status::Error,
        checks::init(None, Flavour::Systemd, false, None).status
    );
}

/// A distribution as the machine has it, under a prefix of its own.
fn distro(name: &str, generation: Generation) -> Distro {
    let prefix = Path::new("/opt/ros").join(name);
    Distro {
        name: name.to_string(),
        prefix,
        generation,
    }
}

#[test]
fn ros_is_named_with_its_generation_and_its_prefix() {
    use crate::cli::ros::inspect::distro::Generation;

    let jazzy = distro("jazzy", Generation::Ros2);
    let noetic = distro("noetic", Generation::Ros1);

    // The one the shell uses, then the only one installed.
    let shell = checks::ros(std::slice::from_ref(&jazzy), Some(noetic.clone()), 1);
    assert_eq!("ROS 1 Noetic at /opt/ros/noetic", shell.message);
    assert_eq!(Status::Ok, shell.status);
    assert_eq!(
        "ROS 2 Jazzy at /opt/ros/jazzy",
        checks::ros(std::slice::from_ref(&jazzy), None, 0).message
    );

    // Several installed and none chosen: said, with how to choose.
    let both = checks::ros(
        &[jazzy.clone(), distro("humble", Generation::Ros2)],
        None,
        1,
    );
    assert_eq!(Status::Warning, both.status);
    assert_eq!(
        "several are installed, and this shell sources none: ROS 2 Jazzy, ROS 2 Humble",
        both.message
    );
    assert!(
        both.help.unwrap().contains("source "),
        "the help says to source one"
    );

    // None installed: fine where nothing needs it, a warning where the file sources scripts.
    let none = checks::ros(&[], None, 0);
    assert_eq!(Status::Ok, none.status);
    let missing = checks::ros(&[], None, 2);
    assert_eq!(Status::Warning, missing.status);
    assert_eq!("no ROS found under /opt/ros", missing.message);
}

#[test]
fn a_missing_source_script_is_an_error_each() {
    let missing = [PathBuf::from("/opt/ros/humble/setup.bash")];
    let found = checks::scripts(&missing);
    assert_eq!(1, found.len());
    assert_eq!(Status::Error, found[0].status);
    assert_eq!(
        "source script /opt/ros/humble/setup.bash does not exist",
        found[0].message
    );
    assert_eq!("source-scripts", found[0].name);
    assert!(checks::scripts(&[]).is_empty());
}

#[test]
fn a_workspace_with_packages_is_built_or_asked_to_be() {
    let packages = ["demo".to_string(), "chassis".to_string()];

    // No packages: nothing to build, nothing to say.
    assert!(checks::built("the workspace", &[], true).is_none());

    let ok = checks::built("the workspace", &packages, true).unwrap();
    assert_eq!(Status::Ok, ok.status);
    assert_eq!("the workspace is built: install/setup.bash", ok.message);
    assert_eq!(
        Some("the workspace/install/setup.bash"),
        ok.looked_at.as_deref()
    );

    let unbuilt = checks::built("the workspace", &packages, false).unwrap();
    assert_eq!(Status::Warning, unbuilt.status);
    assert_eq!("the workspace is not built", unbuilt.message);
    assert_eq!("run `rbm build`", unbuilt.help.unwrap());

    // A tree below the workspace is named by its directory.
    assert_eq!(
        "/home/ros/robot_ws/src/driver_ws is not built",
        checks::built("/home/ros/robot_ws/src/driver_ws", &packages, false)
            .unwrap()
            .message
    );
}

fn looked(found: &[Found]) -> Vec<(String, Found)> {
    found
        .iter()
        .enumerate()
        .map(|(index, found)| (format!("command {index}"), found.clone()))
        .collect()
}

#[test]
fn the_commands_are_counted_and_the_missing_ones_named() {
    use checks::Found::{No, NotAsked, Yes};

    assert!(checks::commands(&[]).is_none());
    // A service whose scripts are missing is not asked, and does not count.
    assert!(checks::commands(&looked(&[NotAsked])).is_none());

    let all = checks::commands(&looked(&[Yes, Yes, NotAsked])).unwrap();
    assert_eq!(Status::Ok, all.status);
    assert_eq!("2 of 2 commands found after sourcing", all.message);

    let some = checks::commands(&looked(&[
        Yes,
        No("no `talker` on the PATH after sourcing".to_string()),
        No("`b.launch` is not a launch file of `demo`".to_string()),
    ]))
    .unwrap();
    assert_eq!(Status::Error, some.status);
    assert_eq!(
        "1 of 3 commands found after sourcing; not found: command 1 (no `talker` on the PATH after sourcing); command 2 (`b.launch` is not a launch file of `demo`)",
        some.message
    );
    assert!(some.help.is_some());
}

/// A unit of a workspace in a temporary directory, by the text of its table.
fn a_unit(directory: &Path, extra: &str) -> Unit {
    let path = directory.join("rbm.toml");
    std::fs::write(
        &path,
        format!("[[services]]\nname = \"talker\"\ncommand = \"a\"\n{extra}"),
    )
    .unwrap();
    Workspace::open(&path).unwrap().units().remove(0)
}

fn state(unit: &Unit, active: &str, boot: &str) -> UnitState {
    UnitState {
        id: unit.unit.clone(),
        load_state: "loaded".to_string(),
        active_state: active.to_string(),
        sub_state: "dead".to_string(),
        unit_file_state: boot.to_string(),
        description: String::new(),
        restarts: None,
        active_for: None,
        result: None,
        exit: None,
    }
}

fn in_place(as_written: bool) -> checks::OnDisk {
    checks::OnDisk {
        there: true,
        as_described: true,
        as_written,
    }
}

#[test]
fn a_unit_file_missing_or_different_is_an_error_and_rbm_s_own_lines_a_warning() {
    let temp = tempfile::TempDir::new().unwrap();
    let unit = a_unit(temp.path(), "");
    let missing = [checks::OnDisk {
        there: false,
        as_described: false,
        as_written: false,
    }];
    let found = checks::units(std::slice::from_ref(&unit), &missing, None);
    assert_eq!(1, found.len());
    assert_eq!(Status::Error, found[0].status);
    assert_eq!(
        "talker.service is not installed: its unit file is missing",
        found[0].message
    );
    assert_eq!("run `rbm apply`", found[0].help.as_deref().unwrap());

    let edited = [checks::OnDisk {
        there: true,
        as_described: false,
        as_written: false,
    }];
    let found = checks::units(std::slice::from_ref(&unit), &edited, None);
    assert_eq!(
        "talker.service is not as its file describes it",
        found[0].message
    );

    // Right as the service reads it, but written by an rbm before: a warning,
    // as `apply` writes it again without a question.
    let old = [in_place(false)];
    let found = checks::units(std::slice::from_ref(&unit), &old, None);
    assert_eq!(Status::Warning, found[0].status);
    assert_eq!(
        "talker.service differs from its file in the lines of rbm alone",
        found[0].message
    );

    // In place and as written: one line for all of them.
    let two = [unit.clone(), unit.clone()];
    let found = checks::units(&two, &[in_place(true), in_place(true)], None);
    assert_eq!(
        "2 of 2 unit files in place and as their files describe them",
        found[0].message
    );
    assert_eq!(Status::Ok, found[0].status);
    assert!(checks::units(&[], &[], None).is_empty());
}

#[test]
fn a_service_is_as_its_file_wants_it_in_the_manager() {
    let temp = tempfile::TempDir::new().unwrap();
    let unit = a_unit(temp.path(), "");
    let files = [in_place(true)];

    // Where the manager is not asked, nothing is said of the state.
    assert_eq!(
        1,
        checks::units(std::slice::from_ref(&unit), &files, None).len()
    );

    let up = [state(&unit, "active", "enabled")];
    assert_eq!(
        "1 of 1 unit files in place and as their files describe them",
        checks::units(std::slice::from_ref(&unit), &files, Some(&up))[0].message
    );

    let down = [state(&unit, "inactive", "disabled")];
    let found = checks::units(std::slice::from_ref(&unit), &files, Some(&down));
    assert_eq!(Status::Error, found[0].status);
    assert_eq!(
        "talker.service is inactive and is not enabled on boot",
        found[0].message
    );
    assert_eq!("run `rbm apply`", found[0].help.as_deref().unwrap());

    // One that failed, or that keeps restarting, is not helped by `apply`:
    // its log says why.
    let failed = [state(&unit, "failed", "enabled")];
    let found = checks::units(std::slice::from_ref(&unit), &files, Some(&failed));
    assert_eq!("talker.service has failed", found[0].message);
    assert_eq!("`rbm logs talker` says why", found[0].help.clone().unwrap());

    let mut restarting = state(&unit, "activating", "enabled");
    restarting.sub_state = "auto-restart".to_string();
    let found = checks::units(std::slice::from_ref(&unit), &files, Some(&[restarting]));
    assert_eq!("talker.service keeps restarting", found[0].message);
    assert_eq!("`rbm logs talker` says why", found[0].help.clone().unwrap());

    // In place, but the manager knows nothing of it.
    let found = checks::units(std::slice::from_ref(&unit), &files, Some(&[]));
    assert_eq!(
        "talker.service is in place, but systemd knows nothing of it",
        found[0].message
    );
    assert_eq!(Status::Error, found[0].status);

    // A service that starts only when named is left to whoever starts it.
    let manual = a_unit(temp.path(), "start = \"manual\"\n");
    let down = [state(&manual, "inactive", "disabled")];
    let found = checks::units(std::slice::from_ref(&manual), &files, Some(&down));
    assert_eq!(Status::Ok, found[0].status);
}

#[test]
fn a_manager_that_cannot_be_asked_is_said() {
    let said = checks::unasked(Flavour::Systemd, Some("Failed to connect to bus"));
    assert_eq!(Status::Warning, said.status);
    assert_eq!(
        "systemd could not be asked what it knows of the services: Failed to connect to bus",
        said.message
    );
    assert_eq!(
        "their state is not checked; `systemctl status` says why",
        said.help.unwrap()
    );
    assert_eq!(
        "launchd could not be asked what it knows of the services",
        checks::unasked(Flavour::Launchd, None).message
    );
}

#[test]
fn the_journal_is_root_s_until_the_group_is_joined() {
    assert!(checks::journal(None, Some("ros")).is_none());
    assert!(checks::journal(Some(true), Some("ros")).is_none());
    let found = checks::journal(Some(false), Some("ros")).unwrap();
    assert_eq!(Status::Warning, found.status);
    assert_eq!(
        "the journal is root's here: `sudo usermod -aG systemd-journal ros` spares the password",
        found.message
    );
}

#[test]
fn the_dds_variables_are_compared_with_the_services() {
    let temp = tempfile::TempDir::new().unwrap();
    let plain = a_unit(temp.path(), "");
    // Without a file there is nothing to compare.
    assert!(checks::variables(&[], &[]).is_empty());

    // Unset on both sides, or the same: fine.
    let found = checks::variables(&[], std::slice::from_ref(&plain));
    assert_eq!(Status::Ok, found[0].status);
    assert_eq!(
        "ROS_DOMAIN_ID, RMW_IMPLEMENTATION and ROS_LOCALHOST_ONLY agree between this shell and the services",
        found[0].message
    );
    let domain = a_unit(temp.path(), "environment = { ROS_DOMAIN_ID = \"42\" }\n");
    assert_eq!(
        Status::Ok,
        checks::variables(
            &[("ROS_DOMAIN_ID".into(), "42".into())],
            std::slice::from_ref(&domain)
        )[0]
        .status
    );

    // Set in the shell and different for the services, or the other way round.
    let shell = [("ROS_DOMAIN_ID".to_string(), "7".to_string())];
    let found = checks::variables(&shell, std::slice::from_ref(&domain));
    assert_eq!(Status::Warning, found[0].status);
    assert_eq!(
        "this shell has ROS_DOMAIN_ID=7, the services get 42",
        found[0].message
    );
    assert_eq!("run `rbm set ros2`", found[0].help.as_deref().unwrap());
    let found = checks::variables(&[], std::slice::from_ref(&domain));
    assert_eq!(
        "this shell sets no ROS_DOMAIN_ID, the services get 42",
        found[0].message
    );
    let found = checks::variables(&shell, &[plain]);
    assert_eq!(
        "this shell has ROS_DOMAIN_ID=7, the services get nothing",
        found[0].message
    );
}

/// The report of `checks`, with the exit code it comes to, opened as the
/// command opens it when it is text.
fn shown(checks: &[Check], file: Option<&Path>, json: bool) -> (String, String, i32) {
    let (shell, human, result) = captured_shell();
    if !json {
        super::checking(&shell, file);
    }
    let code = report(&shell, checks, json).map_or_else(|error| error.exit_code(), |()| 0);
    (human.text(), result.text(), code)
}

#[test]
fn the_report_lines_up_and_fails_with_any_error() {
    let checks = [
        checks::init(Some("systemd"), Flavour::Systemd, false, Some("255")),
        Check::error(
            "talker.service",
            "talker.service is not as its file describes it",
            "run `rbm apply`",
        ),
        Check::warning(
            "variables",
            "this shell has ROS_DOMAIN_ID=7",
            "run `rbm set ros2`",
        ),
    ];
    let file = Path::new("/home/ros/robot_ws/rbm.toml");
    let (human, result, code) = shown(&checks, Some(file), false);

    // Progress on the human channel, the report on the result channel.
    assert_eq!(
        "    Checking /home/ros/robot_ws/rbm.toml and this machine\n",
        human
    );
    assert_eq!(
        concat!(
            "     [     ok] systemd 255 is running\n",
            "     [  error] talker.service is not as its file describes it\n",
            "               help: run `rbm apply`\n",
            "     [warning] this shell has ROS_DOMAIN_ID=7\n",
            "               help: run `rbm set ros2`\n",
            "    Finished 3 checks: 1 ok, 1 warning, 1 error\n",
        ),
        result
    );
    assert_eq!(EXIT_FAILURE, code);

    // Without a file, the machine alone; with warnings only, the code is 0.
    let only = [Check::warning("file", "no rbm.toml here", "run `rbm init`")];
    let (human, result, code) = shown(&only, None, false);
    assert_eq!("    Checking this machine\n", human);
    assert!(
        result.ends_with("Finished 1 checks: 0 ok, 1 warning, 0 errors\n"),
        "{result}"
    );
    assert_eq!(0, code);

    // All well: the code is 0.
    let ok = [Check::ok("manager", "systemd is running")];
    assert_eq!(0, shown(&ok, None, false).2);
}

#[test]
fn the_json_document_says_the_summary_and_each_check() {
    let checks = [
        Check::ok("manager", "systemd 255 is running"),
        Check::error(
            "talker.service",
            "talker.service is not installed",
            "run `rbm apply`",
        ),
    ];
    let (human, result, code) = shown(&checks, None, true);
    assert!(human.is_empty(), "{human}");
    assert_eq!(EXIT_FAILURE, code);
    assert_eq!(
        concat!(
            "{\n",
            "  \"summary\": {\n",
            "    \"checks\": 2,\n",
            "    \"ok\": 1,\n",
            "    \"warnings\": 0,\n",
            "    \"errors\": 1\n",
            "  },\n",
            "  \"checks\": [\n",
            "    {\n",
            "      \"name\": \"manager\",\n",
            "      \"status\": \"ok\",\n",
            "      \"message\": \"systemd 255 is running\",\n",
            "      \"help\": null\n",
            "    },\n",
            "    {\n",
            "      \"name\": \"talker.service\",\n",
            "      \"status\": \"error\",\n",
            "      \"message\": \"talker.service is not installed\",\n",
            "      \"help\": \"run `rbm apply`\"\n",
            "    }\n",
            "  ]\n",
            "}\n",
        ),
        result
    );
}

#[test]
fn a_command_is_read_for_its_program_and_its_package() {
    use super::{Need, needs};
    use Need::{Executable, Installed, Launch, Program};

    let run = || {
        vec![
            Executable {
                package: "demo".into(),
                executable: "talker".into(),
            },
            Installed("ros2run".into()),
        ]
    };

    assert_eq!(vec![Program("ros2".into())], needs("ros2 topic list"));
    assert_eq!(
        run(),
        needs("ros2 run demo talker --ros-args -r __ns:=/robot")
    );
    // The verb of `ros2` is a package of its own, which a partial
    // installation may lack while `ros2` itself is there.
    assert_eq!(
        vec![
            Launch {
                package: "demo".into(),
                file: "talker.launch.py".into()
            },
            Installed("ros2launch".into())
        ],
        needs("ros2 launch demo talker.launch.py")
    );
    // A launch file by its path names no package.
    assert_eq!(
        vec![Program("ros2".into())],
        needs("ros2 launch /tmp/own.launch.py")
    );
    // ROS 1 has no such split.
    assert_eq!(
        vec![Executable {
            package: "demo".into(),
            executable: "talker".into()
        }],
        needs("rosrun demo talker")
    );

    // Variables in front, a path to the program, and several commands.
    assert_eq!(
        vec![Program("ros2".into()), Program("grep".into())],
        needs("FOO=bar /usr/bin/ros2 topic list | grep a")
    );
    let mut expected = vec![Program("bash".into())];
    expected.extend(run());
    assert_eq!(expected, needs("bash -c 'echo a' && ros2 run demo talker"));
    assert!(needs("\"unterminated").is_empty());
}

/// Where the checks of a service stand, as the doctor was told.
fn verdict(state: State, failing: &[&str]) -> Verdict {
    Verdict {
        unit: String::new(),
        state,
        failing: failing.iter().map(|why| why.to_string()).collect(),
        failures: usize::from(state == State::Unhealthy) as u32 * 3,
        total: failing.len().max(1),
        last: None,
        next: None,
    }
}

#[test]
fn an_unhealthy_service_is_an_error_that_says_why_and_one_still_starting_a_warning() {
    let healthy = verdict(State::Healthy, &[]);
    let unhealthy = verdict(State::Unhealthy, &["port 8765 is closed"]);
    let looked = [("driver.service", &healthy), ("bridge.service", &unhealthy)];
    let checks = checks::health(&looked);
    assert_eq!(1, checks.len(), "the healthy one is not spoken of");
    assert_eq!(Status::Error, checks[0].status);
    assert_eq!("bridge.service", checks[0].name);
    assert_eq!(
        "bridge.service is unhealthy: 1 of 1 checks fail: port 8765 is closed",
        checks[0].message
    );
    assert_eq!(
        Some("see what it wrote with `rbm logs bridge`"),
        checks[0].help.as_deref()
    );

    // Still starting after a failed run: a warning, with the same way in.
    let starting = verdict(State::Starting, &["port 8765 is closed"]);
    let checks = checks::health(&[("driver.service", &starting)]);
    assert_eq!(Status::Warning, checks[0].status);
    assert_eq!(
        "driver.service is starting: 1 of 1 checks fail: port 8765 is closed",
        checks[0].message
    );
    assert_eq!(
        Some("see what it wrote with `rbm logs driver`"),
        checks[0].help.as_deref()
    );

    // All healthy: one line says so.
    let checks = checks::health(&[("a.service", &healthy), ("b.service", &healthy)]);
    assert_eq!(
        "2 services with health checks are healthy",
        checks[0].message
    );
    assert_eq!(Status::Ok, checks[0].status);
    assert!(checks[0].help.is_none());

    // Never run, or not running: nothing, as its state check says that.
    let never_ran = verdict(State::Starting, &[]);
    let not_running = verdict(State::Unhealthy, &[health::NOT_RUNNING]);
    assert!(checks::health(&[("a.service", &never_ran), ("b.service", &not_running)]).is_empty());
}

#[test]
fn the_health_of_the_services_is_in_the_report_and_the_document() {
    let unhealthy = verdict(State::Unhealthy, &["port 8765 is closed"]);
    let starting = verdict(State::Starting, &["port 8765 is closed"]);
    let mut checks = checks::health(&[
        ("bridge.service", &unhealthy),
        ("driver.service", &starting),
    ]);
    checks.push(Check::ok("manager", "systemd is running"));
    let (_human, result, code) = shown(&checks, None, false);
    assert_eq!(
        concat!(
            "     [  error] bridge.service is unhealthy: 1 of 1 checks fail: port 8765 is closed\n",
            "               help: see what it wrote with `rbm logs bridge`\n",
            "     [warning] driver.service is starting: 1 of 1 checks fail: port 8765 is closed\n",
            "               help: see what it wrote with `rbm logs driver`\n",
            "     [     ok] systemd is running\n",
            "    Finished 3 checks: 1 ok, 1 warning, 1 error\n",
        ),
        result
    );
    assert_eq!(EXIT_FAILURE, code);

    let (_human, json, _) = shown(&checks, None, true);
    assert!(
        json.contains(
            "\"name\": \"bridge.service\",\n      \"status\": \"error\",\n      \"message\": \"bridge.service is unhealthy: 1 of 1 checks fail: port 8765 is closed\",\n      \"help\": \"see what it wrote with `rbm logs bridge`\""
        ),
        "{json}"
    );
}
