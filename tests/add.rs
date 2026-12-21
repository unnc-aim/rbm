//! The `add` wizard on a real terminal, against a workspace whose `ros2` is a
//! stand-in: it answers what the ROS 2 command line would, and writes down
//! what it was asked.

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use support::{DOWN, ENTER, SPACE, on_a_terminal, which};

/// A built workspace with two packages, `demo` and `toolbox`, and a `ros2`
/// that answers for them. Returns its directory, the config file, and the log
/// of what `ros2` was asked.
fn workspace() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let ws = temp.path().join("ws");
    let install = ws.join("install");
    let demo = install.join("demo/share/demo");
    for directory in [
        install.join("bin"),
        demo.join("launch"),
        demo.join("config"),
        install.join("demo/share/ament_index/resource_index/packages"),
        install.join("toolbox/share/ament_index/resource_index/packages"),
    ] {
        std::fs::create_dir_all(directory).unwrap();
    }
    std::fs::write(
        install.join("demo/share/ament_index/resource_index/packages/demo"),
        "",
    )
    .unwrap();
    std::fs::write(
        install.join("toolbox/share/ament_index/resource_index/packages/toolbox"),
        "",
    )
    .unwrap();
    std::fs::write(demo.join("launch/talker.launch.xml"), "<launch/>\n").unwrap();
    std::fs::write(
        demo.join("config/params.yaml"),
        "node:\n  ros__parameters:\n",
    )
    .unwrap();

    // What sourcing the workspace does: its packages come first, and its
    // own programs are on the PATH.
    std::fs::write(
        install.join("setup.bash"),
        format!(
            "export AMENT_PREFIX_PATH=\"{demo_prefix}:{toolbox_prefix}${{AMENT_PREFIX_PATH:+:$AMENT_PREFIX_PATH}}\"\nexport PATH=\"{bin}:$PATH\"\n",
            demo_prefix = install.join("demo").display(),
            toolbox_prefix = install.join("toolbox").display(),
            bin = install.join("bin").display(),
        ),
    )
    .unwrap();
    let log = temp.path().join("ros2.log");
    std::fs::write(&log, "").unwrap();
    std::fs::write(
        install.join("bin/ros2"),
        format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> '{log}'
case "$*" in
  'pkg executables demo') printf 'demo talker\ndemo listener\n' ;;
  'launch demo talker.launch.xml --show-args')
    cat <<'ARGS'
Arguments (pass arguments as '<name>:=<value>'):

    'robot_name':
        the name of the robot
        (default: 'anymal_c')

    'period':
        how long to wait, in seconds
ARGS
    ;;
esac
"#,
            log = log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(
        install.join("bin/ros2"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();

    let config = ws.join("rbm.toml");
    std::fs::write(
        &config,
        "# The demo workspace\n\n[runtime]\nuser = \"ros\"\nsetup = [\"install/setup.bash\"]\n",
    )
    .unwrap();
    (temp, ws, log)
}

/// A ROS 1 workspace as `catkin_make` leaves it: the package in `src`, what
/// it built into `devel`, and a `rospack` and a `roslaunch` that answer for
/// them the way ROS 1 Noetic does.
fn ros1_workspace() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let ws = temp.path().join("ws");
    let package = ws.join("src/demo");
    let devel = ws.join("devel");
    for directory in [
        package.join("launch"),
        package.join("config"),
        devel.join("lib/demo"),
        devel.join("bin"),
    ] {
        std::fs::create_dir_all(directory).unwrap();
    }
    std::fs::write(
        package.join("package.xml"),
        "<package format=\"2\"><name>demo</name></package>\n",
    )
    .unwrap();
    std::fs::write(
        package.join("launch/talker.launch"),
        "<launch><arg name=\"plain\"/></launch>\n",
    )
    .unwrap();
    // A ROS 2 launch file is not one to ROS 1.
    std::fs::write(package.join("launch/other.launch.py"), "<launch/>\n").unwrap();
    std::fs::write(package.join("config/params.yaml"), "talker:\n  rate: 10\n").unwrap();
    for executable in ["talker", "listener"] {
        let path = devel.join("lib/demo").join(executable);
        std::fs::write(&path, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let log = temp.path().join("ros1.log");
    std::fs::write(&log, "").unwrap();
    std::fs::write(
        devel.join("setup.sh"),
        format!(
            "export ROS_VERSION=1\nexport CMAKE_PREFIX_PATH=\"{devel}\"\nexport PATH=\"{bin}:$PATH\"\n",
            devel = devel.display(),
            bin = devel.join("bin").display()
        ),
    )
    .unwrap();
    std::fs::write(
        devel.join("bin/rospack"),
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log}'\nprintf 'catkin /opt/ros/noetic/share/catkin\\ndemo {package}\\n'\n",
            log = log.display(),
            package = package.display()
        ),
    )
    .unwrap();
    std::fs::write(
        devel.join("bin/roslaunch"),
        format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> '{log}'
case "$*" in
  '--ros-args demo talker.launch')
    cat <<'ARGS'
Required Arguments:
  plain: undocumented
Optional Arguments:
  robot_name (default "anymal"): the name of the robot
  number (default "5"): undocumented
ARGS
    ;;
esac
"#,
            log = log.display()
        ),
    )
    .unwrap();
    for program in ["rospack", "roslaunch"] {
        std::fs::set_permissions(
            devel.join("bin").join(program),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    }

    let config = ws.join("rbm.toml");
    std::fs::write(
        &config,
        "# The ROS 1 workspace\n\n[runtime]\nuser = \"ros\"\nsetup = [\"devel/setup.sh\"]\n",
    )
    .unwrap();
    (temp, ws, log)
}

#[test]
fn the_wizard_adds_a_ros1_package_through_rospack_and_roslaunch() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (temp, ws, log) = ros1_workspace();

    // Tick the only package, run its launch file, give the argument that has
    // no default, take the defaults of the others and every name after.
    let keys = [SPACE, ENTER, ENTER]
        .concat()
        .into_iter()
        .chain(b"on\r".iter().copied())
        .chain([ENTER, ENTER, ENTER, ENTER, ENTER].concat())
        .collect::<Vec<u8>>();
    let shown = on_a_terminal(&ws, &[], &["add"], Some("Packages to add"), &keys);

    assert!(
        shown.contains("robot_name  (the name of the robot) anymal"),
        "{shown:?}"
    );
    assert!(shown.contains("wrote 1 service(s) to"), "{shown:?}");
    let text = std::fs::read_to_string(ws.join("rbm.toml")).unwrap();
    assert!(
        text.contains(
            "command = \"roslaunch demo talker.launch plain:=on robot_name:=anymal number:=5\""
        ),
        "{text}"
    );
    // The package was found with ROS 1's own tools, never ROS 2's.
    assert_eq!(
        "list\n--ros-args demo talker.launch\n",
        std::fs::read_to_string(&log).unwrap()
    );
    let listed = support::rbm(&ws, &["list"]);
    assert_eq!("demo.service\n", listed);
    drop(temp);
}

#[test]
fn the_wizard_adds_a_service_by_asking_how_to_run_it() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (temp, ws, log) = workspace();

    // Tick the first package, run its first launch file, take the default of
    // the first argument, give the second, and take every name after.
    let keys = [SPACE, ENTER, ENTER, ENTER]
        .concat()
        .into_iter()
        .chain(b"2\r".iter().copied())
        .chain([ENTER, ENTER, ENTER].concat())
        .collect::<Vec<u8>>();
    let shown = on_a_terminal(&ws, &[], &["add"], Some("Packages to add"), &keys);

    assert!(
        shown.contains("Packages to add"),
        "terminal showed: {shown:?}"
    );
    assert!(shown.contains("[demo] choose how to run it"), "{shown:?}");
    assert!(
        shown.contains("robot_name  (the name of the robot) anymal_c"),
        "{shown:?}"
    );
    assert!(
        shown.contains("period  (how long to wait, in seconds) 2"),
        "{shown:?}"
    );
    assert!(shown.contains("wrote 1 service(s) to"), "{shown:?}");
    assert_eq!(
        "# The demo workspace\n\n[runtime]\nuser = \"ros\"\nsetup = [\"install/setup.bash\"]\n\
         \n[[service]]\nname = \"demo\"\ncommand = \"ros2 launch demo talker.launch.xml robot_name:=anymal_c period:=2\"\n\
         description = \"demo\"\n",
        std::fs::read_to_string(ws.join("rbm.toml")).unwrap()
    );
    // The workspace was looked into through its own command line.
    assert_eq!(
        "pkg executables demo\nlaunch demo talker.launch.xml --show-args\n",
        std::fs::read_to_string(&log).unwrap()
    );
    let listed = support::rbm(&ws, &["list"]);
    assert_eq!("demo.service\n", listed);
    drop(temp);
}

#[test]
fn a_package_named_on_the_command_line_can_be_run_as_an_executable() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, ws, _log) = workspace();
    // The third way is `run: listener`; then no parameter, no parameter file,
    // and every default after.
    let keys = [DOWN, DOWN, ENTER]
        .concat()
        .into_iter()
        .chain([ENTER, ENTER, ENTER, ENTER, ENTER].concat())
        .collect::<Vec<u8>>();
    let shown = on_a_terminal(
        &ws,
        &[],
        &["add", "demo"],
        Some("choose how to run it"),
        &keys,
    );

    assert!(shown.contains("run: listener"), "{shown:?}");
    assert!(
        shown.contains("[demo] a parameter file for it?"),
        "{shown:?}"
    );
    assert_eq!(
        "ros2 run demo listener\n",
        std::fs::read_to_string(ws.join("rbm.toml"))
            .unwrap()
            .lines()
            .find(|line| line.starts_with("command = "))
            .map(|line| line
                .trim_start_matches("command = \"")
                .trim_end_matches('"'))
            .map_or_else(String::new, |command| format!("{command}\n"))
    );
}

#[test]
fn a_package_outside_the_workspace_is_refused() {
    let (_temp, ws, _log) = workspace();
    let output = support::rbm_run(&ws, &["add", "foxglove_bridge"]);
    assert_eq!(Some(101), output.status.code());
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(
        text.contains("package 'foxglove_bridge' is not installed in this workspace"),
        "{text}"
    );
    assert!(
        text.contains("help: for a package that came with ROS"),
        "{text}"
    );
    // There is nothing for `--force` or `--dry-run` to answer here: the
    // options do not exist.
    let output = support::rbm_run(&ws, &["add", "--force"]);
    assert_eq!(Some(2), output.status.code());
}

#[test]
fn without_a_terminal_nothing_is_chosen_and_nothing_is_written() {
    let (_temp, ws, _log) = workspace();
    let before = std::fs::read_to_string(ws.join("rbm.toml")).unwrap();
    // Standard input is at its end: there is nobody to pick a package.
    let output = support::rbm_run(&ws, &["add"]);
    assert!(output.status.success(), "{:?}", output.stderr);
    assert_eq!(
        before,
        std::fs::read_to_string(ws.join("rbm.toml")).unwrap()
    );
}
