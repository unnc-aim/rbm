//! The `add` wizard on a real terminal, against a workspace whose `ros2` is a
//! stand-in: it answers what the ROS 2 command line would about the arguments
//! of a launch file, and writes down what it was asked. The executables are
//! where a build puts them, as the wizard reads them from there.

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use support::{
    CTRL_C, DOWN, END, ENTER, ESC, PAGE_DOWN, SPACE, on_a_terminal, on_the_terminal, plain, which,
};

/// A `ros2` in `bin` that writes down what it was asked, in `log`, and
/// answers as ROS 2 Jazzy does for the packages of the fixtures.
fn stand_in(bin: &Path, log: &Path) {
    std::fs::write(log, "").unwrap();
    std::fs::write(
        bin.join("ros2"),
        format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> '{log}'
case "$*" in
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
  'launch foxglove_bridge foxglove_bridge_launch.xml --show-args') printf "No arguments.\n" ;;
esac
"#,
            log = log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(bin.join("ros2"), std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A file that may be run, as a built executable is.
fn executable(path: &Path) {
    std::fs::write(path, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// What a workspace has after `colcon build`: two packages, `demo` and
/// `toolbox`, under `install/`, and the setup script that puts them first.
/// `demo` has a launch file and two executables, `toolbox` one executable.
fn built(ws: &Path) {
    let install = ws.join("install");
    let demo = install.join("demo/share/demo");
    for directory in [
        install.join("bin"),
        demo.join("launch"),
        demo.join("config"),
        install.join("demo/lib/demo"),
        install.join("toolbox/lib/toolbox"),
        install.join("demo/share/ament_index/resource_index/packages"),
        install.join("toolbox/share/ament_index/resource_index/packages"),
    ] {
        std::fs::create_dir_all(directory).unwrap();
    }
    for name in ["talker", "listener"] {
        executable(&install.join("demo/lib/demo").join(name));
    }
    executable(&install.join("toolbox/lib/toolbox/toolbox"));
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
}

/// A package of the ROS installation, in its ament index with `runs` saying
/// whether it has an executable.
fn indexed(ros: &Path, name: &str, runs: bool) {
    let index = ros.join("share/ament_index/resource_index/packages");
    std::fs::create_dir_all(&index).unwrap();
    std::fs::write(index.join(name), "").unwrap();
    if runs {
        let lib = ros.join("lib").join(name);
        std::fs::create_dir_all(&lib).unwrap();
        executable(&lib.join(name));
    }
}

/// A built workspace with two packages, `demo` and `toolbox`, and a `ros2`
/// that answers for them. Returns its directory, the config file, and the log
/// of what `ros2` was asked.
fn workspace() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let ws = temp.path().join("ws");
    built(&ws);
    let log = temp.path().join("ros2.log");
    stand_in(&ws.join("install/bin"), &log);

    let config = ws.join("rbm.toml");
    std::fs::write(
        &config,
        "# The demo workspace\n\n[default]\nuser = \"ros\"\nsource_scripts = [\"install/setup.bash\"]\n",
    )
    .unwrap();
    (temp, ws, log)
}

/// A ROS installation beside a workspace, as `/opt/ros/jazzy` is beside one:
/// a setup script, `foxglove_bridge` in it with a launch file and an
/// executable, and a `ros2` that answers for every package here. The
/// workspace is as `rbm init` leaves it, naming the setup script of the
/// installation and its own; `built_too` says whether the workspace was
/// built. Returns the workspace and the log of `ros2`.
fn beside_ros(built_too: bool) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let ros = temp.path().join("ros");
    let packages = ros.join("share/ament_index/resource_index/packages");
    for directory in [
        ros.join("bin"),
        packages.clone(),
        ros.join("share/foxglove_bridge/launch"),
        ros.join("lib/foxglove_bridge"),
    ] {
        std::fs::create_dir_all(directory).unwrap();
    }
    std::fs::write(packages.join("foxglove_bridge"), "").unwrap();
    executable(&ros.join("lib/foxglove_bridge/foxglove_bridge"));
    std::fs::write(
        ros.join("share/foxglove_bridge/launch/foxglove_bridge_launch.xml"),
        "<launch/>\n",
    )
    .unwrap();
    let log = temp.path().join("ros2.log");
    stand_in(&ros.join("bin"), &log);
    std::fs::write(
        ros.join("setup.bash"),
        format!(
            "export ROS_VERSION=2\nexport AMENT_PREFIX_PATH=\"{ros}${{AMENT_PREFIX_PATH:+:$AMENT_PREFIX_PATH}}\"\nexport PATH=\"{bin}:$PATH\"\n",
            ros = ros.display(),
            bin = ros.join("bin").display()
        ),
    )
    .unwrap();

    let ws = temp.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    if built_too {
        built(&ws);
    }
    std::fs::write(
        ws.join("rbm.toml"),
        format!(
            "# The robot\n\n[default]\nuser = \"ros\"\nsource_scripts = [\"{}\", \"install/setup.bash\"]\n",
            ros.join("setup.bash").display()
        ),
    )
    .unwrap();
    (temp, ws, log)
}

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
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
        "# The ROS 1 workspace\n\n[default]\nuser = \"ros\"\nsource_scripts = [\"devel/setup.sh\"]\n",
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
        "# The demo workspace\n\n[default]\nuser = \"ros\"\nsource_scripts = [\"install/setup.bash\"]\n\
         \n[[services]]\nname = \"demo\"\ncommand = \"ros2 launch demo talker.launch.xml robot_name:=anymal_c period:=2\"\n\
         description = \"demo\"\n",
        std::fs::read_to_string(ws.join("rbm.toml")).unwrap()
    );
    // The executables were read off the filesystem: of ROS 2 only the
    // arguments of the launch file were asked.
    assert_eq!(
        "launch demo talker.launch.xml --show-args\n",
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
    // The third way is `run: talker`, after the launch file and `listener`,
    // which comes first; then no parameter, no parameter file, and every
    // default after.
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

    assert!(shown.contains("run: talker"), "{shown:?}");
    assert!(
        shown.contains("[demo] a parameter file for it?"),
        "{shown:?}"
    );
    assert_eq!(
        "ros2 run demo talker\n",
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
    let text = stderr(&output);
    assert!(
        text.contains("package 'foxglove_bridge' is not installed in this workspace"),
        "{text}"
    );
    assert!(
        text.contains("help: for a package from outside the workspace, rerun with `--external`"),
        "{text}"
    );
    // There is nothing for `--force` or `--dry-run` to answer here: the
    // options do not exist.
    let output = support::rbm_run(&ws, &["add", "--force"]);
    assert_eq!(Some(2), output.status.code());
}

#[test]
fn a_workspace_that_was_never_built_is_still_looked_into() {
    let (_temp, ws, _log) = beside_ros(false);
    let before = std::fs::read_to_string(ws.join("rbm.toml")).unwrap();

    // The source script of the workspace is not there: that is said, and what
    // the one of the installation brings in is still looked into. Without
    // `--external` none of it is the workspace's own, and the way to it is said.
    let output = support::rbm_run(&ws, &["add"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stderr(&output);
    assert!(
        text.contains(&format!(
            "warning: source script not found: {}; looking into the rest without it\n",
            ws.join("install/setup.bash").display()
        )),
        "{text}"
    );
    assert!(
        text.contains(
            "no package of this workspace is installed; build it first (`colcon build`), or pass `--external` for the packages from outside the workspace"
        ),
        "{text}"
    );

    // A package that came with ROS is refused by name, with the way to it.
    let output = support::rbm_run(&ws, &["add", "foxglove_bridge"]);
    assert_eq!(Some(101), output.status.code());
    let text = stderr(&output);
    assert!(
        text.contains("package 'foxglove_bridge' is not installed in this workspace"),
        "{text}"
    );
    assert!(
        text.contains("help: for a package from outside the workspace, rerun with `--external`"),
        "{text}"
    );
    // With `--external` everything was searched: what is left is to build.
    let output = support::rbm_run(&ws, &["add", "--external", "demo"]);
    assert_eq!(Some(101), output.status.code());
    assert!(
        stderr(&output).contains("help: build the workspace first (`colcon build`)"),
        "{}",
        stderr(&output)
    );

    // Nothing was written.
    assert_eq!(
        before,
        std::fs::read_to_string(ws.join("rbm.toml")).unwrap()
    );
}

#[test]
fn with_external_a_package_from_outside_is_added_with_a_setup_of_its_own() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, ws, log) = beside_ros(false);
    // Run its launch file, which takes no argument; then take every name,
    // and write. `-e` is `--external` in short.
    let keys = [ENTER, ENTER, ENTER, ENTER].concat();
    let shown = on_a_terminal(
        &ws,
        &[],
        &["add", "-e", "foxglove_bridge"],
        Some("choose how to run it"),
        &keys,
    );

    assert!(
        shown.contains("launch: foxglove_bridge_launch.xml"),
        "{shown:?}"
    );
    // The preview says what source scripts the service is written with.
    assert!(shown.contains("source_scripts = ["), "{shown:?}");

    // The service carries the source scripts that are there, so that it runs without
    // the workspace ever being built.
    let text = std::fs::read_to_string(ws.join("rbm.toml")).unwrap();
    assert!(
        text.contains(concat!(
            "[[services]]\n",
            "name = \"foxglove-bridge\"\n",
            "command = \"ros2 launch foxglove_bridge foxglove_bridge_launch.xml\"\n",
            "description = \"foxglove_bridge\"\n",
            "source_scripts = [\"",
        )),
        "{text}"
    );
    assert!(
        text.ends_with(&format!(
            "source_scripts = [\"{}\"]\n",
            ws.parent().unwrap().join("ros/setup.bash").display()
        )),
        "{text}"
    );
    // Of the installation only the arguments of the launch file were asked.
    assert_eq!(
        "launch foxglove_bridge foxglove_bridge_launch.xml --show-args\n",
        std::fs::read_to_string(&log).unwrap()
    );

    // At deploy time the service is not skipped over the missing script of
    // the workspace: its unit is written.
    let systemctl = ws.join("systemctl");
    support::fake_systemctl(&ws, &ws.join("systemctl.log"));
    let planned = support::program()
        .args(["apply", "--dry-run"])
        .env("RBM_SYSTEMCTL", &systemctl)
        .current_dir(&ws)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let text = stderr(&planned);
    assert!(planned.status.success(), "{text}");
    assert!(
        text.contains("Planned write foxglove-bridge.service to "),
        "{text}"
    );
    assert!(!text.contains("skipping"), "{text}");
}

#[test]
fn the_packages_of_the_workspace_are_offered_first_and_what_is_outside_after_them() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, ws, _log) = beside_ros(true);

    // Without `--external`, a package that came with ROS is not in the list.
    let shown = on_a_terminal(&ws, &[], &["add"], Some("Packages to add"), ENTER);
    assert!(
        shown.contains("demo") && shown.contains("toolbox"),
        "{shown:?}"
    );
    assert!(!shown.contains("foxglove_bridge"), "{shown:?}");

    // With it, after the ones of the workspace. Type to narrow the list down
    // to it, tick it, run its launch file, and take every name after.
    let keys = b"fox"
        .iter()
        .copied()
        .chain([SPACE, ENTER, ENTER, ENTER, ENTER, ENTER].concat())
        .collect::<Vec<u8>>();
    let shown = on_a_terminal(
        &ws,
        &[],
        &["add", "--external"],
        Some("Packages to add"),
        &keys,
    );
    let toolbox = shown.find("toolbox").expect("toolbox is offered");
    let bridge = shown.find("foxglove_bridge").expect("ROS is offered");
    assert!(toolbox < bridge, "{shown:?}");
    assert!(shown.contains("wrote 1 service(s) to"), "{shown:?}");

    // It needs nothing of the workspace: its source scripts are those of the
    // installation alone, whatever the file says for its own services.
    let text = std::fs::read_to_string(ws.join("rbm.toml")).unwrap();
    assert!(
        text.ends_with(&format!(
            "description = \"foxglove_bridge\"\nsource_scripts = [\"{}\"]\n",
            ws.parent().unwrap().join("ros/setup.bash").display()
        )),
        "{text}"
    );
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

#[test]
fn cancelling_the_list_ends_the_wizard_without_asking_another_way() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, ws, _log) = workspace();
    let before = std::fs::read_to_string(ws.join("rbm.toml")).unwrap();
    for (key, named) in [(CTRL_C, "ctrl+c"), (ESC, "esc")] {
        let shown = on_the_terminal(&ws, &[], &["add"], Some("Packages to add"), key, None);
        let text = plain(&String::from_utf8_lossy(&shown.bytes));
        assert_eq!(Some(130), shown.code, "{named}: {text:?}");
        assert!(
            text.contains("Packages to add cancelled"),
            "{named}: {text:?}"
        );
        // Not the numbered list of a process without a terminal.
        assert!(!text.contains("[0]"), "{named}: {text:?}");
    }
    assert_eq!(
        before,
        std::fs::read_to_string(ws.join("rbm.toml")).unwrap()
    );
}

#[test]
fn a_list_longer_than_the_terminal_scrolls_with_the_cursor() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, ws, _log) = beside_ros(true);
    let ros = ws.parent().unwrap().join("ros");
    for name in [
        "camera_driver",
        "diagnostic_updater",
        "examples_talkers",
        "filters",
        "flir_camera_desc",
        "force_torque_sensor",
    ] {
        indexed(&ros, name, true);
    }
    // Eight rows show four of the nine packages. Page down, then on to the
    // end of the list, where `foxglove_bridge` is: tick it, run its launch
    // file, and cancel the name after. Nothing is written, and the last one
    // was the one under the cursor.
    let keys = [PAGE_DOWN, END, SPACE, ENTER, ENTER, ESC].concat();
    let shown = on_the_terminal(
        &ws,
        &[],
        &["add", "--external"],
        Some("Packages to add"),
        &keys,
        Some("8 70"),
    );
    let text = plain(&String::from_utf8_lossy(&shown.bytes));
    assert!(
        text.contains("[foxglove_bridge] choose how to run it launch: foxglove_bridge_launch.xml"),
        "{text:?}"
    );
    assert!(text.contains("unit_name cancelled"), "{text:?}");
    assert_eq!(Some(130), shown.code);
    assert!(
        !ws.join("rbm.toml")
            .to_string_lossy()
            .contains("foxglove-bridge")
    );
}

#[test]
fn only_what_has_something_to_run_is_offered() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, ws, _log) = beside_ros(true);
    let ros = ws.parent().unwrap().join("ros");
    // In the index with nothing to run, as a library is.
    indexed(&ros, "rclcpp", false);

    let shown = on_the_terminal(
        &ws,
        &[],
        &["add", "-e"],
        Some("Packages to add"),
        ESC,
        Some("12 60"),
    );
    let text = plain(&String::from_utf8_lossy(&shown.bytes));
    assert!(text.contains("[ ] toolbox"), "{text:?}");
    assert!(text.contains("[ ] foxglove_bridge"), "{text:?}");
    assert!(!text.contains("rclcpp"), "{text:?}");

    // Named all the same: not passed over in silence, as what it is.
    let output = support::rbm_run(&ws, &["add", "-e", "rclcpp"]);
    assert_eq!(Some(101), output.status.code());
    assert!(
        stderr(&output).contains("package 'rclcpp' has no launch file or executable to run"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn a_workspace_whose_packages_have_nothing_to_run_says_so() {
    let (_temp, ws, _log) = workspace();
    for directory in [
        "install/demo/share/demo/launch",
        "install/demo/lib",
        "install/toolbox/lib",
    ] {
        std::fs::remove_dir_all(ws.join(directory)).unwrap();
    }
    let output = support::rbm_run(&ws, &["add"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("no package has a launch file or an executable to run"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn the_setup_scripts_are_sourced_once_a_minute() {
    let (_temp, ws, _log) = workspace();
    let log = ws.join("sourced.log");
    let setup = ws.join("install/setup.bash");
    std::fs::write(
        &setup,
        format!(
            "echo >> '{}'\n{}",
            log.display(),
            std::fs::read_to_string(&setup).unwrap()
        ),
    )
    .unwrap();
    let times = || std::fs::read_to_string(&log).unwrap().lines().count();

    // What the scripts bring in is kept: the run after the first is instant.
    support::rbm_run(&ws, &["add"]);
    support::rbm_run(&ws, &["add"]);
    assert_eq!(1, times());

    // Until the scripts change, which is seen at once.
    std::fs::write(
        &setup,
        format!("{}# edited\n", std::fs::read_to_string(&setup).unwrap()),
    )
    .unwrap();
    support::rbm_run(&ws, &["add"]);
    assert_eq!(2, times());
}

#[test]
fn ros2_without_an_ament_index_is_said() {
    let temp = tempfile::tempdir().unwrap();
    let ws = temp.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(
        ws.join("setup.bash"),
        "export ROS_VERSION=2\n# and nothing else\n",
    )
    .unwrap();
    std::fs::write(
        ws.join("rbm.toml"),
        "[default]\nsource_scripts = [\"setup.bash\"]\n",
    )
    .unwrap();
    let output = support::rbm_run(&ws, &["add"]);
    assert_eq!(Some(101), output.status.code());
    assert!(
        stderr(&output)
            .contains("No ament package index is available. Source ROS 2 or build the workspace."),
        "{}",
        stderr(&output)
    );
}
