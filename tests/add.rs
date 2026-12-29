//! The `add` wizard on a real terminal, against a workspace whose `ros2` is a
//! stand-in: it answers what the ROS 2 command line would about the arguments
//! of a launch file, and writes down what it was asked. The executables are
//! where a build puts them, as the wizard reads them from there.

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use support::{
    CTRL_C, DELETE, DOWN, END, ENTER, ESC, HOME, LEFT, PAGE_DOWN, RIGHT, SPACE, TAB, UP,
    on_a_terminal, on_the_terminal, painted, plain, which,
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

/// A `colcon` in `bin` that writes down what it was asked, in `log`, and lays
/// down what a build of `demo` would under `install/`: the package with one
/// executable in its ament index, and the setup script that puts it first.
fn building_colcon(bin: &Path, log: &Path) -> PathBuf {
    std::fs::create_dir_all(bin).unwrap();
    std::fs::write(log, "").unwrap();
    let colcon = bin.join("colcon");
    std::fs::write(
        &colcon,
        format!(
            r#"#!/bin/sh
printf 'cwd=%s args=%s\n' "$PWD" "$*" >> '{log}'
D="$PWD/install/demo"
mkdir -p "$D/lib/demo" "$D/share/ament_index/resource_index/packages"
printf '#!/bin/sh\n' > "$D/lib/demo/talker"
chmod +x "$D/lib/demo/talker"
: > "$D/share/ament_index/resource_index/packages/demo"
printf 'export AMENT_PREFIX_PATH="%s:$AMENT_PREFIX_PATH"\n' "$D" > "$PWD/install/setup.bash"
"#,
            log = log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&colcon, std::fs::Permissions::from_mode(0o755)).unwrap();
    colcon
}

/// A workspace with sources, `demo` under `src/`, and nothing built, beside a
/// ROS installation as [`beside_ros`] has it, with a `colcon` that builds it.
/// Returns the workspace, that `colcon`, and the log of what it was asked.
fn unbuilt() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let (temp, ws, _log) = beside_ros(false);
    std::fs::create_dir_all(ws.join("src/demo")).unwrap();
    std::fs::write(
        ws.join("src/demo/package.xml"),
        "<package><name>demo</name></package>",
    )
    .unwrap();
    let log = temp.path().join("colcon.log");
    let colcon = building_colcon(&temp.path().join("bin"), &log);
    (temp, ws, colcon, log)
}

/// `rbm` in `directory` with `colcon` as its stand-in, in a session without a
/// terminal to ask on, as a script would run it.
fn add_unattended(directory: &Path, colcon: &Path, arguments: &[&str]) -> std::process::Output {
    use std::os::unix::process::CommandExt;

    let mut command = support::program();
    command
        .env("RBM_COLCON", colcon)
        .args(arguments)
        .current_dir(directory)
        .stdin(std::process::Stdio::null());
    // SAFETY: called in the child between fork and exec, where only `setsid`
    // runs; should that fail, the terminal this test has is kept.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    command.output().unwrap()
}

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The `command` of every service in the file of the workspace, as it spells
/// them.
fn commands_of(ws: &Path) -> Vec<String> {
    std::fs::read_to_string(ws.join("rbm.toml"))
        .unwrap()
        .lines()
        .filter_map(|line| line.strip_prefix("command = "))
        .map(|command| command.trim_matches('"').to_string())
        .collect()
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
    // no default, take the default of the others and every name after.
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

    // Tick the first package: its first question is how to run it, with
    // nothing asked before. Run its first launch file, take the default of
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
    // Straight into the questions of the package: nothing asks before them
    // whether to answer or to take the defaults.
    assert!(
        shown.contains("Packages to add demo\r\n[demo] choose how to run it"),
        "{shown:?}"
    );
    for absent in ["answer its questions", "or take the defaults"] {
        assert!(!shown.contains(absent), "{absent}: {shown:?}");
    }
    // Under the question, as a row to tick beside the ways.
    assert!(
        shown.contains("[demo] choose how to run it launch: talker.launch.xml"),
        "{shown:?}"
    );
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
    // Untick the launch file, tick the third way, `run: talker`, after
    // `listener`; then no parameter, no parameter file, and every default
    // after.
    let keys = [SPACE, DOWN, DOWN, SPACE, ENTER]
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
fn a_service_can_take_its_defaults_instead_of_answers() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, ws, _log) = workspace();
    // `toolbox` has one executable and nothing to pass: tick the row of the
    // defaults under its one question, and it runs under the name it would be
    // given anyway, without another question.
    let keys = [DOWN, SPACE, ENTER, ENTER].concat();
    let shown = on_a_terminal(
        &ws,
        &[],
        &["add", "toolbox"],
        Some("choose how to run it"),
        &keys,
    );

    // The row ticked beside the way that was ticked from the start: the row
    // wins.
    assert!(
        shown.contains("[toolbox] choose how to run it run: toolbox, all defaults of this package"),
        "{shown:?}"
    );
    let file = std::fs::canonicalize(&ws).unwrap().join("rbm.toml");
    assert!(
        shown.contains(&format!("Write them to {}? yes", file.display())),
        "{shown:?}"
    );
    assert!(shown.contains("wrote 1 service(s) to"), "{shown:?}");
    // Not its name; and with no package after it, nothing of the ones that
    // follow, under the question or anywhere.
    for absent in ["unit_name", "all that follow"] {
        assert!(!shown.contains(absent), "{absent}: {shown:?}");
    }
    assert_eq!(commands_of(&ws), ["ros2 run toolbox toolbox"]);
    assert!(
        std::fs::read_to_string(ws.join("rbm.toml"))
            .unwrap()
            .ends_with(concat!(
                "name = \"toolbox-toolbox\"\n",
                "command = \"ros2 run toolbox toolbox\"\n",
                "description = \"toolbox (toolbox)\"\n",
            )),
        "{}",
        std::fs::read_to_string(ws.join("rbm.toml")).unwrap()
    );
}

#[test]
fn an_argument_without_a_default_is_asked_for_all_the_same() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, ws, _log) = workspace();
    // Of the two arguments of `demo`, `period` has no default: tick the row
    // of the defaults under how to run it, and that argument is the only
    // question left before the write. It has nothing to take, so no row
    // stands under it.
    let keys = [END, SPACE, ENTER]
        .concat()
        .into_iter()
        .chain(b"fast\r".iter().copied())
        .chain([ENTER].concat())
        .collect::<Vec<u8>>();
    let shown = on_a_terminal(
        &ws,
        &[],
        &["add", "demo"],
        Some("choose how to run it"),
        &keys,
    );

    assert!(
        shown.contains("period  (how long to wait, in seconds) fast"),
        "{shown:?}"
    );
    assert!(shown.contains("wrote 1 service(s) to"), "{shown:?}");
    // `robot_name`, which has a default, is left to the launch file, and the
    // name stands; with no rows, the keys of the rows are not told either.
    for absent in ["robot_name", "unit_name", "type to answer"] {
        assert!(!shown.contains(absent), "{absent}: {shown:?}");
    }
    assert_eq!(
        commands_of(&ws),
        ["ros2 launch demo talker.launch.xml period:=fast"]
    );
}

#[test]
fn the_defaults_hold_for_every_service_that_follows() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, ws, _log) = beside_ros(true);
    // Tick the three packages, then under the ways of `demo` the row of the
    // defaults for it and all that follow, beside the way that was ticked
    // from the start: the row wins. What is left to answer is the argument of
    // `demo` that has no default, then the write.
    let keys = [SPACE, DOWN, SPACE, DOWN, SPACE, ENTER, END, SPACE, ENTER]
        .concat()
        .into_iter()
        .chain(b"3\r".iter().copied())
        .chain([ENTER].concat())
        .collect::<Vec<u8>>();
    let shown = on_a_terminal(
        &ws,
        &[],
        &["add", "--external"],
        Some("Packages to add"),
        &keys,
    );

    assert!(
        shown.contains(
            "[demo] choose how to run it launch: talker.launch.xml, all defaults, this package and all that follow"
        ),
        "{shown:?}"
    );
    assert!(shown.contains("wrote 3 service(s) to"), "{shown:?}");
    // `toolbox` and `foxglove_bridge` were not asked a thing, nor the name
    // and the description of `demo`.
    for absent in ["[toolbox]", "[foxglove_bridge]", "unit_name", "description"] {
        assert!(!shown.contains(absent), "{absent}: {shown:?}");
    }
    assert_eq!(
        commands_of(&ws),
        [
            "ros2 launch demo talker.launch.xml period:=3",
            "ros2 run toolbox toolbox",
            "ros2 launch foxglove_bridge foxglove_bridge_launch.xml",
        ]
    );
}

#[test]
fn the_defaults_taken_at_a_name_hold_for_every_service_that_follows() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, ws, _log) = beside_ros(true);
    // Tick the three packages and answer for `demo` up to its name. There,
    // down from the text goes to the rows, and down again stops on the last
    // one: Enter takes the defaults for this package and all that follow. The
    // description of `demo` is not asked, nor a thing of the two after it.
    let keys = [SPACE, DOWN, SPACE, DOWN, SPACE, ENTER, ENTER, ENTER]
        .concat()
        .into_iter()
        .chain(b"3\r".iter().copied())
        .chain([DOWN, DOWN, DOWN, ENTER, ENTER].concat())
        .collect::<Vec<u8>>();
    let shown = on_a_terminal(
        &ws,
        &[],
        &["add", "--external"],
        Some("Packages to add"),
        &keys,
    );

    assert!(
        shown.contains("robot_name  (the name of the robot) anymal_c"),
        "{shown:?}"
    );
    assert!(
        shown.contains("unit_name all defaults, this package and all that follow"),
        "{shown:?}"
    );
    assert!(shown.contains("wrote 3 service(s) to"), "{shown:?}");
    for absent in ["description", "[toolbox]", "[foxglove_bridge]"] {
        assert!(!shown.contains(absent), "{absent}: {shown:?}");
    }
    // `robot_name` was answered before the defaults were taken, and so is
    // passed as it would have been.
    assert_eq!(
        commands_of(&ws),
        [
            "ros2 launch demo talker.launch.xml robot_name:=anymal_c period:=3",
            "ros2 run toolbox toolbox",
            "ros2 launch foxglove_bridge foxglove_bridge_launch.xml",
        ]
    );
}

#[test]
fn the_defaults_taken_at_an_argument_give_the_name_and_leave_the_rest_to_the_launch_file() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (temp, ws, _log) = ros1_workspace();
    // Of the three arguments of `talker.launch`, `plain` has no default, and
    // is asked for all the same. At `robot_name`, the first one after it,
    // take the row of the defaults: `number` is left to the launch file, and
    // the service takes the name and the description it would be given anyway.
    let keys = [ENTER]
        .concat()
        .into_iter()
        .chain(b"on\r".iter().copied())
        .chain([DOWN, ENTER].concat())
        .chain([ENTER].concat())
        .collect::<Vec<u8>>();
    let shown = on_a_terminal(
        &ws,
        &[],
        &["add", "demo"],
        Some("choose how to run it"),
        &keys,
    );

    assert!(
        shown.contains("robot_name  (the name of the robot) all defaults of this package"),
        "{shown:?}"
    );
    assert!(shown.contains("wrote 1 service(s) to"), "{shown:?}");
    // The arguments with a default, `robot_name` and `number` after the one
    // asked for, the name and the description were not asked: the two are
    // left to the launch file; and with no package after `demo`, nothing of
    // the ones that follow.
    for absent in ["number", "unit_name", "description", "all that follow"] {
        assert!(!shown.contains(absent), "{absent}: {shown:?}");
    }
    let text = std::fs::read_to_string(ws.join("rbm.toml")).unwrap();
    assert!(
        text.ends_with(concat!(
            "[[services]]\n",
            "name = \"demo\"\n",
            "command = \"roslaunch demo talker.launch plain:=on\"\n",
            "description = \"demo\"\n",
        )),
        "{text}"
    );
    drop(temp);
}

#[test]
fn the_defaults_are_taken_by_number_without_a_terminal() {
    let (_temp, ws, _log) = workspace();
    // Under the one way of `toolbox`, 1 is the row of the defaults; with
    // nothing left to read, the write takes its default, which is yes.
    let output = support::rbm_answered(&ws, "1\n", &["add", "toolbox"]);
    let text = stderr(&output);
    assert!(
        text.contains(concat!(
            "[toolbox] choose how to run it\n",
            "  [0] run: toolbox\n",
            "  [1] all defaults of this package\n",
        )),
        "{text}"
    );
    assert!(!text.contains("answer its questions"), "{text}");
    assert!(!text.contains("unit_name"), "{text}");
    assert_eq!(commands_of(&ws), ["ros2 run toolbox toolbox"]);
}

#[test]
fn without_a_terminal_a_row_is_taken_by_typing_its_words() {
    let (_temp, ws, _log) = workspace();
    // The first way as it is ticked, then at `robot_name` the row of the
    // defaults by its words, whatever their case; `period`, which has no
    // default, is asked for as it is.
    let output = support::rbm_answered(
        &ws,
        "\nAll Defaults of this Package\nfast\n",
        &["add", "demo"],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stderr(&output);
    // Under the ways, the row comes numbered as they do.
    assert!(
        text.contains("  [3] all defaults of this package\n"),
        "{text}"
    );
    // The label as it always stands, the row under it, and the prompt again
    // under that, where the answer goes.
    assert!(
        text.contains(concat!(
            "robot_name  (the name of the robot) [default: anymal_c]:\n",
            "  all defaults of this package\n",
            "robot_name  (the name of the robot) [default: anymal_c]:\n",
        )),
        "{text}"
    );
    // Nothing to take under an argument without a default: no row between
    // its label and what comes after the questions.
    assert!(
        text.contains(concat!(
            "period  (how long to wait, in seconds) (required):\n",
            "Services to write:\n",
        )),
        "{text}"
    );
    assert!(!text.contains("unit_name"), "{text}");
    assert_eq!(
        commands_of(&ws),
        ["ros2 launch demo talker.launch.xml period:=fast"]
    );
    assert!(
        std::fs::read_to_string(ws.join("rbm.toml"))
            .unwrap()
            .ends_with(concat!(
                "[[services]]\n",
                "name = \"demo\"\n",
                "command = \"ros2 launch demo talker.launch.xml period:=fast\"\n",
                "description = \"demo\"\n",
            )),
        "{}",
        std::fs::read_to_string(ws.join("rbm.toml")).unwrap()
    );
}

/// The key of backspace, as a terminal hands it over in raw mode.
const BACKSPACE: &[u8] = b"\x7f";

#[test]
fn a_question_with_rows_is_answered_from_its_text_wherever_the_arrows_went() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, ws, _log) = workspace();
    // At `robot_name`: down to the row, up back to the text, and type over
    // the default; at `period`, which has no rows, type as well; then the
    // name, the description and the write.
    let keys = [ENTER, DOWN, UP]
        .concat()
        .into_iter()
        .chain(b"dingo\r".iter().copied())
        .chain(b"fast\r".iter().copied())
        .chain([ENTER, ENTER, ENTER].concat())
        .collect::<Vec<u8>>();
    let shown = on_the_terminal(
        &ws,
        &[],
        &["add", "demo"],
        Some("choose how to run it"),
        &keys,
        Some("24 80"),
    );
    let text = plain(&String::from_utf8_lossy(&shown.bytes));
    // Every line of the question, the rows among them, on a row of its own.
    for (position, byte) in shown.bytes.iter().enumerate() {
        assert!(
            byte != &b'\n' || (position > 0 && shown.bytes[position - 1] == b'\r'),
            "a line ends with a bare newline: {text:?}"
        );
    }
    assert_eq!(Some(0), shown.code, "{text:?}");
    assert!(
        text.contains("robot_name  (the name of the robot) dingo"),
        "{text:?}"
    );

    // From a row, typing is back on the text at once, and erasing too. The
    // name and the description are said, so neither is asked.
    let keys = [ENTER, DOWN]
        .concat()
        .into_iter()
        .chain(b"ding".iter().copied())
        .chain(BACKSPACE.iter().copied())
        .chain(b"go\r".iter().copied())
        .chain(b"fast\r".iter().copied())
        .chain([ENTER].concat())
        .collect::<Vec<u8>>();
    let shown = on_a_terminal(
        &ws,
        &[],
        &["add", "demo", "--name", "other", "--description", "Other"],
        Some("choose how to run it"),
        &keys,
    );
    assert!(
        shown.contains("robot_name  (the name of the robot) dingo"),
        "{shown:?}"
    );
    assert_eq!(
        commands_of(&ws),
        [
            "ros2 launch demo talker.launch.xml robot_name:=dingo period:=fast",
            "ros2 launch demo talker.launch.xml robot_name:=dingo period:=fast",
        ]
    );
    assert!(
        std::fs::read_to_string(ws.join("rbm.toml"))
            .unwrap()
            .ends_with(concat!(
                "name = \"other\"\n",
                "command = \"ros2 launch demo talker.launch.xml robot_name:=dingo period:=fast\"\n",
                "description = \"Other\"\n",
            )),
        "{}",
        std::fs::read_to_string(ws.join("rbm.toml")).unwrap()
    );
}

#[test]
fn tab_and_the_right_arrow_take_a_default_as_typed_to_change_it() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, ws, _log) = workspace();
    // At `robot_name` the default is taken by Tab and changed at its end; at
    // the name by the right arrow, and changed in its middle.
    let keys = ENTER
        .to_vec()
        .into_iter()
        .chain([TAB, BACKSPACE].concat())
        .chain(b"x\r".iter().copied())
        .chain(b"2\r".iter().copied())
        .chain([RIGHT, BACKSPACE].concat())
        .chain(b"o2\r".iter().copied())
        .chain([ENTER, ENTER].concat())
        .collect::<Vec<u8>>();
    let shown = on_a_terminal(
        &ws,
        &[],
        &["add", "demo"],
        Some("choose how to run it"),
        &keys,
    );
    // The keys under a question that has a default say so, and what was taken
    // stands where the answer goes, as typed.
    assert!(
        shown.contains("type to answer · tab the default · ↑↓ the choices"),
        "{shown:?}"
    );
    assert!(shown.contains("> anymal_x"), "{shown:?}");
    assert!(shown.contains("> demo2"), "{shown:?}");
    assert_eq!(
        commands_of(&ws),
        ["ros2 launch demo talker.launch.xml robot_name:=anymal_x period:=2"]
    );
    assert!(
        std::fs::read_to_string(ws.join("rbm.toml"))
            .unwrap()
            .contains("name = \"demo2\"\n"),
        "{shown:?}"
    );
}

/// Ctrl+A, Ctrl+E, Ctrl+K, Ctrl+U and Ctrl+W, as a terminal hands them over
/// in raw mode.
const CTRL_A: &[u8] = b"\x01";
const CTRL_E: &[u8] = b"\x05";
const CTRL_K: &[u8] = b"\x0b";
const CTRL_U: &[u8] = b"\x15";
const CTRL_W: &[u8] = b"\x17";

#[test]
fn a_typed_line_is_edited_like_an_input_with_the_rest_of_the_default_dim() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, ws, _log) = workspace();
    // At `robot_name`: three letters, with the rest of the default dim after
    // them; two steps left, a letter in, the next one deleted; End and
    // Backspace, Home and a letter in front; Ctrl+E and Backspace, Ctrl+A
    // and a letter in front; Ctrl+A again and Ctrl+K, which leaves nothing,
    // so the whole default stands dim; Right takes it, and a step left a
    // letter goes in before its last letter. At the name: Ctrl+W from two
    // letters, Ctrl+U from one, and Home with a letter in front of what is
    // left.
    let keys = ENTER
        .to_vec()
        .into_iter()
        .chain(b"any".iter().copied())
        .chain([LEFT, LEFT].concat())
        .chain(b"x".iter().copied())
        .chain([DELETE].concat())
        .chain([END, BACKSPACE, HOME].concat())
        .chain(b"d".iter().copied())
        .chain([CTRL_E].concat())
        .chain([BACKSPACE].concat())
        .chain([CTRL_A].concat())
        .chain(b"e".iter().copied())
        .chain([CTRL_A, CTRL_K, RIGHT, LEFT].concat())
        .chain(b"x\r".iter().copied())
        .chain(b"2\r".iter().copied())
        .chain(b"de".iter().copied())
        .chain([CTRL_W].concat())
        .chain(b"x".iter().copied())
        .chain([CTRL_U].concat())
        .chain(b"talk".iter().copied())
        .chain([HOME].concat())
        .chain(b"s\r".iter().copied())
        .chain([ENTER, ENTER].concat())
        .collect::<Vec<u8>>();
    let shown = on_the_terminal(
        &ws,
        &[],
        &["--color", "always", "add", "demo"],
        Some("choose how to run it"),
        &keys,
        None,
    );
    let bytes = String::from_utf8_lossy(&shown.bytes).to_string();
    // What is left of the default stands dim after what is typed of it, as a
    // shell suggests, and whole once nothing is typed.
    assert!(
        bytes.contains(&format!("> any{}", painted(&["2"], "mal_c"))),
        "{bytes:?}"
    );
    assert!(
        bytes.contains(&format!("> {}", painted(&["2"], "anymal_c"))),
        "{bytes:?}"
    );
    // The keys under a question with a default still say Tab takes it.
    let text = plain(&bytes);
    assert!(
        text.contains("robot_name  (the name of the robot) anymal_xc"),
        "{text:?}"
    );
    assert!(text.contains("unit_name stalk"), "{text:?}");
    assert!(
        std::fs::read_to_string(ws.join("rbm.toml"))
            .unwrap()
            .contains("name = \"stalk\"\n"),
        "{text:?}"
    );
    assert_eq!(
        commands_of(&ws),
        ["ros2 launch demo talker.launch.xml robot_name:=anymal_xc period:=2"]
    );
}

/// A workspace under a directory with a config of its own, and a home
/// directory with one: where the wizard has other configs to offer. Returns
/// the config above the workspace and the home directory.
fn under_another_config(temp: &Path) -> (PathBuf, PathBuf) {
    let home = temp.join("home");
    std::fs::create_dir_all(&home).unwrap();
    // The one above has a directory of its own for unit files, for `--apply`.
    std::fs::write(
        temp.join("rbm.toml"),
        format!(
            "# The workspace above\n\n[default]\nuser = \"ros\"\n\n[systemd]\nunit_dir = \"{}\"\n",
            temp.join("units").display()
        ),
    )
    .unwrap();
    std::fs::write(
        home.join("rbm.toml"),
        "# The user's\n\n[default]\nuser = \"ros\"\n",
    )
    .unwrap();
    (temp.join("rbm.toml"), home)
}

/// `rbm add demo` on a terminal, with every default taken up to the last
/// question, where `keys` answer.
fn answered_to_the_end(
    ws: &Path,
    variables: &[(&str, &str)],
    arguments: &[&str],
    keys: &[u8],
) -> String {
    on_a_terminal(ws, variables, arguments, Some("choose how to run it"), keys)
}

/// The keys that take `demo` to its last question: how to run it, the default
/// of `robot_name`, `2` for `period`, which has none, and the name and the
/// description.
fn to_the_last_question() -> Vec<u8> {
    [ENTER, ENTER]
        .concat()
        .into_iter()
        .chain(b"2\r".iter().copied())
        .chain([ENTER, ENTER].concat())
        .collect()
}

#[test]
fn the_last_question_names_the_file_by_its_path() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (temp, ws, _log) = workspace();
    let home = temp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let file = std::fs::canonicalize(&ws).unwrap().join("rbm.toml");
    let shown = on_a_terminal(
        &ws,
        &[("HOME", home.to_str().unwrap())],
        &["add", "demo", "--launch", "talker.launch.xml"],
        Some("robot_name"),
        &[ENTER]
            .concat()
            .into_iter()
            .chain(b"2\r".iter().copied())
            .chain([ENTER; 3].concat())
            .collect::<Vec<u8>>(),
    );
    // Nothing else to choose from: the file by its path, and a yes.
    assert!(
        shown.contains(&format!("Write them to {}? yes", file.display())),
        "{shown:?}"
    );
    assert!(!shown.contains("which config"), "{shown:?}");
    assert!(
        shown.contains(&format!("wrote 1 service(s) to {}", file.display())),
        "{shown:?}"
    );
}

#[test]
fn where_other_configs_are_the_last_question_chooses_the_file() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (temp, ws, _log) = workspace();
    let (above, home) = under_another_config(temp.path());
    let above = std::fs::canonicalize(&above).unwrap();
    let user = std::fs::canonicalize(home.join("rbm.toml")).unwrap();
    let own = std::fs::canonicalize(&ws).unwrap().join("rbm.toml");
    let before = std::fs::read_to_string(&own).unwrap();
    // Every default, then the config above the workspace's.
    let shown = answered_to_the_end(
        &ws,
        &[("HOME", home.to_str().unwrap())],
        &["add", "demo"],
        &[to_the_last_question(), [DOWN, ENTER].concat()].concat(),
    );
    // The file planned for first, under the cursor, then the others by their
    // paths, and a row that writes nothing.
    for there in [
        format!(" ❯ {}", own.display()),
        format!("{}, above", above.display()),
        format!("{}, in the home directory", user.display()),
        "write nothing".to_string(),
    ] {
        assert!(shown.contains(&there), "{there}: {shown:?}");
    }
    assert!(
        shown.contains(&format!("wrote 1 service(s) to {}", above.display())),
        "{shown:?}"
    );
    // A service of another file runs with the scripts it was found through,
    // of its own; the file planned for, and the one in the home directory,
    // are as they were.
    let text = std::fs::read_to_string(&above).unwrap();
    assert!(
        text.contains(concat!(
            "name = \"demo\"\n",
            "command = \"ros2 launch demo talker.launch.xml robot_name:=anymal_c period:=2\"\n",
        )),
        "{text}"
    );
    let setup = std::fs::canonicalize(ws.join("install/setup.bash")).unwrap();
    assert!(
        text.contains(&format!("source_scripts = [\"{}\"]", setup.display())),
        "{text}"
    );
    assert_eq!(before, std::fs::read_to_string(&own).unwrap());
    assert_eq!(
        "# The user's\n\n[default]\nuser = \"ros\"\n",
        std::fs::read_to_string(&user).unwrap()
    );
}

#[test]
fn the_last_row_of_the_last_question_writes_nothing() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (temp, ws, _log) = workspace();
    let (above, home) = under_another_config(temp.path());
    let own = std::fs::canonicalize(&ws).unwrap().join("rbm.toml");
    let (own_before, above_before) = (
        std::fs::read_to_string(&own).unwrap(),
        std::fs::read_to_string(&above).unwrap(),
    );
    let shown = answered_to_the_end(
        &ws,
        &[("HOME", home.to_str().unwrap())],
        &["add", "demo"],
        &[to_the_last_question(), [END, ENTER].concat()].concat(),
    );
    assert!(shown.contains("nothing was written"), "{shown:?}");
    assert_eq!(own_before, std::fs::read_to_string(&own).unwrap());
    assert_eq!(above_before, std::fs::read_to_string(&above).unwrap());
}

#[test]
fn a_name_the_chosen_file_has_already_is_asked_about() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (temp, ws, _log) = workspace();
    let (above, home) = under_another_config(temp.path());
    std::fs::write(
        &above,
        "# The workspace above\n\n[systemd]\nunit_dir = \"unused\"\n\n[[services]]\nname = \"demo\"\ncommand = \"ros2 run demo talker\"\n",
    )
    .unwrap();
    let home = home.to_str().unwrap();
    let before = std::fs::read_to_string(&above).unwrap();
    // The config above, where `demo` is already: skipped, and nothing written.
    let shown = answered_to_the_end(
        &ws,
        &[("HOME", home)],
        &["add", "demo"],
        &[
            to_the_last_question(),
            [DOWN, ENTER, DOWN, DOWN, ENTER].concat(),
        ]
        .concat(),
    );
    assert!(
        shown.contains("'demo' is in the file already. What now?"),
        "{shown:?}"
    );
    assert!(shown.contains("nothing was written"), "{shown:?}");
    assert_eq!(before, std::fs::read_to_string(&above).unwrap());

    // Overwritten instead.
    let shown = answered_to_the_end(
        &ws,
        &[("HOME", home)],
        &["add", "demo"],
        &[to_the_last_question(), [DOWN, ENTER, ENTER].concat()].concat(),
    );
    assert!(shown.contains("wrote 1 service(s) to "), "{shown:?}");
    let text = std::fs::read_to_string(&above).unwrap();
    assert!(
        text.contains(
            "command = \"ros2 launch demo talker.launch.xml robot_name:=anymal_c period:=2\""
        ),
        "{text}"
    );
    assert!(!text.contains("ros2 run demo talker"), "{text}");
}

#[test]
fn without_a_terminal_the_file_is_chosen_by_its_number() {
    let (temp, ws, _log) = workspace();
    let (above, _home) = under_another_config(temp.path());
    let above = std::fs::canonicalize(&above).unwrap();
    // The default of `robot_name`, `2` for `period`, and the second row.
    let output = support::rbm_answered(
        &ws,
        "\n2\n1\n",
        &[
            "add",
            "demo",
            "--launch",
            "talker.launch.xml",
            "--name",
            "demo",
            "--description",
            "demo",
        ],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stderr(&output);
    assert!(
        text.contains(&format!("[1] {}, above", above.display())),
        "{text}"
    );
    assert!(
        text.contains(&format!("wrote 1 service(s) to {}", above.display())),
        "{text}"
    );
    assert!(commands_of(&ws).is_empty(), "{text}");
}

#[test]
fn a_file_named_on_the_command_line_is_the_one_asked_about() {
    let (temp, ws, _log) = workspace();
    let (above, _home) = under_another_config(temp.path());
    let own = std::fs::canonicalize(&ws).unwrap().join("rbm.toml");
    let before = std::fs::read_to_string(&above).unwrap();
    // `--config` takes that file and nothing above it.
    let output = support::rbm_answered(
        &ws,
        "\n2\n\n",
        &[
            "add",
            "demo",
            "--launch",
            "talker.launch.xml",
            "--name",
            "demo",
            "--description",
            "demo",
            "--config",
            own.to_str().unwrap(),
        ],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stderr(&output);
    assert!(
        text.contains(&format!("Write them to {}?", own.display())),
        "{text}"
    );
    assert!(!text.contains("which config"), "{text}");
    // An empty line leaves `robot_name` to the launch file.
    assert_eq!(
        ["ros2 launch demo talker.launch.xml period:=2"],
        commands_of(&ws).as_slice()
    );
    assert_eq!(before, std::fs::read_to_string(&above).unwrap());
}

#[test]
fn with_apply_the_services_bring_online_from_the_file_they_went_to() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (temp, ws, _log) = workspace();
    let (_above, home) = under_another_config(temp.path());
    let systemctl = ws.join("systemctl");
    support::fake_systemctl(&ws, &ws.join("systemctl.log"));
    // With how to run it said, the two arguments and the two names come
    // before the last question.
    let shown = on_a_terminal(
        &ws,
        &[
            ("HOME", home.to_str().unwrap()),
            ("RBM_SYSTEMCTL", systemctl.to_str().unwrap()),
        ],
        &["add", "demo", "--launch", "talker.launch.xml", "--apply"],
        Some("robot_name"),
        &[ENTER]
            .concat()
            .into_iter()
            .chain(b"2\r".iter().copied())
            .chain([ENTER, ENTER, DOWN, ENTER].concat())
            .collect::<Vec<u8>>(),
    );
    assert!(shown.contains("wrote 1 service(s) to "), "{shown:?}");
    // Deployed from the config above the workspace's: its unit directory.
    assert!(
        temp.path().join("units/demo.service").is_file(),
        "{shown:?}"
    );
    assert!(
        std::fs::read_to_string(ws.join("systemctl.log"))
            .unwrap()
            .contains("demo.service"),
        "{shown:?}"
    );
}

#[test]
fn every_way_ticked_becomes_a_service() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, ws, _log) = workspace();
    // The launch file of `demo` is ticked from the start: tick `listener`
    // after it, and answer for the two services that gives: the launch file
    // with its arguments, then the executable with a parameter.
    let keys = [DOWN, SPACE, ENTER, ENTER]
        .concat()
        .into_iter()
        .chain(b"5\r".iter().copied())
        .chain([ENTER, ENTER].concat())
        .chain(b"rate:=10\r".iter().copied())
        .chain([ENTER; 6].concat())
        .collect::<Vec<u8>>();
    let shown = on_a_terminal(
        &ws,
        &[],
        &["add", "demo"],
        Some("choose how to run it"),
        &keys,
    );

    assert!(shown.contains("wrote 2 service(s) to"), "{shown:?}");
    assert_eq!(
        commands_of(&ws),
        [
            "ros2 launch demo talker.launch.xml robot_name:=anymal_c period:=5",
            "ros2 run demo listener --ros-args -p rate:=10",
        ]
    );
}

#[test]
fn a_package_with_several_launch_files_names_a_service_after_its_file() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, ws, _log) = workspace();
    std::fs::write(
        ws.join("install/demo/share/demo/launch/other.launch.xml"),
        "<launch/>\n",
    )
    .unwrap();
    // Both launch files, `other` first as the directory lists them and ticked
    // from the start, then `talker`: it takes no argument, and `talker` its
    // own and every default after.
    let keys = [DOWN, SPACE, ENTER, ENTER, ENTER, ENTER]
        .concat()
        .into_iter()
        .chain(b"2\r".iter().copied())
        .chain([ENTER; 3].concat())
        .collect::<Vec<u8>>();
    let shown = on_a_terminal(
        &ws,
        &[],
        &["add", "demo"],
        Some("choose how to run it"),
        &keys,
    );

    assert!(shown.contains("launch: other.launch.xml"), "{shown:?}");
    assert!(shown.contains("wrote 2 service(s) to"), "{shown:?}");
    assert!(shown.contains("unit_name demo-talker"), "{shown:?}");
    assert!(shown.contains("unit_name demo-other"), "{shown:?}");
    assert_eq!(
        commands_of(&ws),
        [
            "ros2 launch demo other.launch.xml",
            "ros2 launch demo talker.launch.xml robot_name:=anymal_c period:=2",
        ]
    );
    let text = std::fs::read_to_string(ws.join("rbm.toml")).unwrap();
    assert!(
        text.contains(concat!(
            "name = \"demo-talker\"\n",
            "command = \"ros2 launch demo talker.launch.xml robot_name:=anymal_c period:=2\"\n",
            "description = \"demo (talker)\"\n",
        )),
        "{text}"
    );
    assert!(
        text.contains(concat!(
            "name = \"demo-other\"\n",
            "command = \"ros2 launch demo other.launch.xml\"\n",
            "description = \"demo (other)\"\n",
        )),
        "{text}"
    );
}

#[test]
fn two_launch_files_of_one_name_are_named_after_their_directories_and_run_by_path() {
    let (_temp, ws, _log) = workspace();
    let launch = ws.join("install/demo/share/demo/launch");
    let top = launch.join("talker.launch.xml");
    let nested = launch.join("other/talker.launch.xml");
    std::fs::create_dir_all(launch.join("other")).unwrap();
    // Not the bytes of the one at the top: a copy of it is offered once.
    std::fs::write(&nested, "<launch version=\"other\"/>\n").unwrap();

    // Each by the path it is known by, since another has its name: the
    // service of the one below `other` is named after the directory too, and
    // a path is run without the package.
    let output = support::rbm_run(
        &ws,
        &["add", "--yes", "demo", "--launch", top.to_str().unwrap()],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    let output = support::rbm_run(
        &ws,
        &["add", "--yes", "demo", "--launch", nested.to_str().unwrap()],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        commands_of(&ws),
        [
            format!("ros2 launch {}", top.display()),
            format!("ros2 launch {}", nested.display()),
        ]
    );
    assert_eq!(
        "demo-talker.service\ndemo-other-talker.service\n",
        support::rbm(&ws, &["list"])
    );
    let text = std::fs::read_to_string(ws.join("rbm.toml")).unwrap();
    assert!(
        text.contains(&format!(
            "name = \"demo-other-talker\"\ncommand = \"ros2 launch {}\"\ndescription = \"demo (other/talker)\"\n",
            nested.display()
        )),
        "{text}"
    );
}

#[test]
fn a_name_another_service_of_this_run_has_is_asked_for_again() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, ws, _log) = workspace();
    std::fs::write(
        ws.join("install/demo/share/demo/launch/other.launch.xml"),
        "<launch/>\n",
    )
    .unwrap();
    // Tick `talker.launch.xml` after `other`, and the executable `talker`: with
    // two launch files, both would be `demo-talker`, so the one that comes
    // last is asked for its name.
    let keys = [DOWN, SPACE, DOWN, DOWN, SPACE, ENTER]
        .concat()
        .into_iter()
        .chain([ENTER, ENTER].concat())
        .chain([ENTER].concat())
        .chain(b"2\r".iter().copied())
        .chain([ENTER; 5].concat())
        .chain(b"demo-node\r".iter().copied())
        .chain([ENTER, ENTER].concat())
        .collect::<Vec<u8>>();
    let text = on_a_terminal(
        &ws,
        &[],
        &["add", "demo"],
        Some("choose how to run it"),
        &keys,
    );

    assert!(
        text.contains("demo-talker is a service of this run already"),
        "{text:?}"
    );
    assert!(text.contains("wrote 3 service(s) to"), "{text:?}");
    assert_eq!(
        commands_of(&ws),
        [
            "ros2 launch demo other.launch.xml",
            "ros2 launch demo talker.launch.xml robot_name:=anymal_c period:=2",
            "ros2 run demo talker",
        ]
    );
    assert!(
        std::fs::read_to_string(ws.join("rbm.toml"))
            .unwrap()
            .contains("name = \"demo-node\"\n"),
        "{}",
        std::fs::read_to_string(ws.join("rbm.toml")).unwrap()
    );
}

#[test]
fn nothing_ticked_leaves_the_package_out() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, ws, _log) = workspace();
    let before = std::fs::read_to_string(ws.join("rbm.toml")).unwrap();
    // Untick the launch file and confirm: nothing is to run, so nothing to
    // add.
    let shown = on_a_terminal(
        &ws,
        &[],
        &["add", "demo"],
        Some("choose how to run it"),
        &[SPACE, ENTER].concat(),
    );
    let text = plain(&shown);
    assert!(
        text.contains("skipping demo: nothing was chosen to run it"),
        "{text:?}"
    );
    assert!(text.contains("nothing to add"), "{text:?}");
    assert_eq!(
        before,
        std::fs::read_to_string(ws.join("rbm.toml")).unwrap()
    );
}

#[test]
fn without_a_terminal_the_first_way_is_run() {
    let (_temp, ws, _log) = workspace();
    // Standard input is at its end: every question takes its default, and
    // among the ways the one ticked from the start.
    let output = support::rbm_run(&ws, &["add", "demo"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        commands_of(&ws),
        ["ros2 launch demo talker.launch.xml robot_name:=anymal_c"]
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
fn an_unbuilt_workspace_is_refused_where_nobody_could_say_yes() {
    let (_temp, ws, colcon, built) = unbuilt();
    let before = std::fs::read_to_string(ws.join("rbm.toml")).unwrap();

    // Without a terminal the question is not asked, nor under `--yes`: the way
    // forward is said, for a package named as for none.
    for arguments in [&["add"][..], &["add", "--yes", "demo"], &["add", "demo"]] {
        let output = add_unattended(&ws, &colcon, arguments);
        assert_eq!(Some(101), output.status.code(), "{arguments:?}");
        let text = stderr(&output);
        assert!(
            text.contains("error: the workspace is not built\n"),
            "{arguments:?}: {text}"
        );
        assert!(
            text.contains("help: run `rbm build`, then `rbm add`\n"),
            "{arguments:?}: {text}"
        );
    }
    // Nothing was built, and nothing written.
    assert_eq!("", std::fs::read_to_string(&built).unwrap());
    assert!(!ws.join("install").exists());
    assert_eq!(
        before,
        std::fs::read_to_string(ws.join("rbm.toml")).unwrap()
    );
}

#[test]
fn the_listing_says_of_an_unbuilt_workspace_that_it_is_not_built() {
    let (_temp, ws, colcon, built) = unbuilt();

    // Only reported, with nothing built for it: exit 0, and none of it offered.
    let output = add_unattended(&ws, &colcon, &["add", "--list"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let shown = stdout(&output);
    assert!(shown.contains("  \"built\": false,\n"), "{shown}");
    assert!(shown.contains("  \"packages\": []\n"), "{shown}");

    // With `--external` what the installation brings in is listed as before,
    // and the workspace is unbuilt all the same.
    let output = add_unattended(&ws, &colcon, &["add", "--list", "--external"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let shown = stdout(&output);
    assert!(shown.contains("  \"built\": false,\n"), "{shown}");
    assert!(shown.contains(r#""name": "foxglove_bridge""#), "{shown}");
    assert_eq!("", std::fs::read_to_string(&built).unwrap());
}

#[test]
fn on_a_terminal_an_unbuilt_workspace_is_built_on_a_yes_and_the_wizard_goes_on() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, ws, colcon, built) = unbuilt();
    let colcon = colcon.display().to_string();

    // Yes is the default. Then tick the package that was installed, run its
    // executable, and take the parameter line and every name after.
    let tick = [SPACE, ENTER].concat();
    let names = [ENTER; 5].concat();
    let shown = support::pressing(
        &ws,
        &[("RBM_COLCON", &colcon)],
        &["add"],
        &[
            support::Pressed {
                wait_for: Some("Build it now"),
                keys: ENTER,
            },
            support::Pressed {
                wait_for: Some("Packages to add"),
                keys: &tick,
            },
            support::Pressed {
                wait_for: Some("choose how to run it"),
                keys: &names,
            },
        ],
        None,
    );
    let text = plain(&String::from_utf8_lossy(&shown.bytes));
    assert!(
        text.contains("This workspace is not built yet. Build it now with `rbm build`?"),
        "{text:?}"
    );
    assert!(
        text.contains(&format!("Building every package in {}", ws.display())),
        "{text:?}"
    );
    assert!(text.contains("wrote 1 service(s) to"), "{text:?}");
    // What `rbm build` runs for the whole workspace: once, in the workspace.
    assert_eq!(
        format!("cwd={} args=build\n", ws.display()),
        std::fs::read_to_string(&built).unwrap()
    );
    assert!(
        commands_of(&ws).contains(&"ros2 run demo talker".to_string()),
        "{}",
        std::fs::read_to_string(ws.join("rbm.toml")).unwrap()
    );
}

#[test]
fn on_a_terminal_an_unbuilt_workspace_is_left_alone_on_a_no_or_a_cancel() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, ws, colcon, built) = unbuilt();
    let before = std::fs::read_to_string(ws.join("rbm.toml")).unwrap();
    let colcon = colcon.display().to_string();

    // No: the way forward is said, as it is without a terminal.
    let no = [DOWN, ENTER].concat();
    let shown = support::pressing(
        &ws,
        &[("RBM_COLCON", &colcon)],
        &["add"],
        &[support::Pressed {
            wait_for: Some("Build it now"),
            keys: &no,
        }],
        None,
    );
    let text = plain(&String::from_utf8_lossy(&shown.bytes));
    assert_eq!(Some(101), shown.code, "{text:?}");
    assert!(
        text.contains("error: the workspace is not built"),
        "{text:?}"
    );
    assert!(
        text.contains("help: run `rbm build`, then `rbm add`"),
        "{text:?}"
    );

    // Esc: cancelled, as any question is.
    let shown = support::pressing(
        &ws,
        &[("RBM_COLCON", &colcon)],
        &["add"],
        &[support::Pressed {
            wait_for: Some("Build it now"),
            keys: ESC,
        }],
        None,
    );
    let text = plain(&String::from_utf8_lossy(&shown.bytes));
    assert_eq!(Some(130), shown.code, "{text:?}");

    assert_eq!("", std::fs::read_to_string(&built).unwrap());
    assert!(!ws.join("install").exists());
    assert_eq!(
        before,
        std::fs::read_to_string(ws.join("rbm.toml")).unwrap()
    );
}

#[test]
fn with_external_an_unbuilt_workspace_goes_on_as_before() {
    if which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let (_temp, ws, colcon, built) = unbuilt();
    let before = std::fs::read_to_string(ws.join("rbm.toml")).unwrap();

    // The build is not offered: the packages from outside are asked about
    // first, as on a workspace that was never built.
    let shown_as = colcon.display().to_string();
    let shown = support::pressing(
        &ws,
        &[("RBM_COLCON", &shown_as)],
        &["add", "--external"],
        &[support::Pressed {
            wait_for: Some("Packages to add"),
            keys: ESC,
        }],
        None,
    );
    let text = plain(&String::from_utf8_lossy(&shown.bytes));
    assert_eq!(Some(130), shown.code, "{text:?}");
    assert!(text.contains("Packages to add cancelled"), "{text:?}");
    assert!(!text.contains("Build it now"), "{text:?}");

    // Without a terminal, nothing is chosen and nothing written, as before.
    let output = add_unattended(&ws, &colcon, &["add", "--external"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(!stderr(&output).contains("the workspace is not built"));
    assert_eq!("", std::fs::read_to_string(&built).unwrap());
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
    let keys = [ENTER; 4].concat();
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
        .chain([SPACE, ENTER].concat())
        .chain([ENTER; 4].concat())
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

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// What a run said, on both of its channels.
fn text_of(output: &std::process::Output) -> String {
    format!("{}{}", stdout(output), stderr(output))
}

#[test]
fn what_could_be_added_is_listed_as_json() {
    let (_temp, ws, log) = workspace();
    let output = support::rbm_run(&ws, &["add", "--list"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let demo = ws.join("install/demo/share/demo");
    assert_eq!(
        format!(
            r#"{{
  "workspace": "{ws}",
  "file": "{ws}/rbm.toml",
  "missing": [],
  "built": true,
  "packages": [
    {{
      "name": "demo",
      "external": false,
      "ways": [
        {{
          "how": "launch",
          "target": "talker.launch.xml",
          "command": "ros2 launch demo talker.launch.xml",
          "name": "demo",
          "description": "demo",
          "in_file": false,
          "source_scripts": null,
          "arguments": [
            {{
              "name": "robot_name",
              "default": "anymal_c",
              "description": "the name of the robot"
            }},
            {{
              "name": "period",
              "default": null,
              "description": "how long to wait, in seconds"
            }}
          ],
          "error": null,
          "config_files": []
        }},
        {{
          "how": "run",
          "target": "listener",
          "command": "ros2 run demo listener",
          "name": "demo-listener",
          "description": "demo (listener)",
          "in_file": false,
          "source_scripts": null,
          "arguments": [],
          "error": null,
          "config_files": [
            "{demo}/config/params.yaml"
          ]
        }},
        {{
          "how": "run",
          "target": "talker",
          "command": "ros2 run demo talker",
          "name": "demo-talker",
          "description": "demo (talker)",
          "in_file": false,
          "source_scripts": null,
          "arguments": [],
          "error": null,
          "config_files": [
            "{demo}/config/params.yaml"
          ]
        }}
      ]
    }},
    {{
      "name": "toolbox",
      "external": false,
      "ways": [
        {{
          "how": "run",
          "target": "toolbox",
          "command": "ros2 run toolbox toolbox",
          "name": "toolbox-toolbox",
          "description": "toolbox (toolbox)",
          "in_file": false,
          "source_scripts": null,
          "arguments": [],
          "error": null,
          "config_files": []
        }}
      ]
    }}
  ]
}}
"#,
            ws = ws.display(),
            demo = demo.display()
        ),
        stdout(&output)
    );
    // Of ROS only what the wizard would ask as well, and nothing of the file
    // changed.
    assert_eq!(
        "launch demo talker.launch.xml --show-args\n",
        std::fs::read_to_string(&log).unwrap()
    );

    // One package by name: that one alone.
    let output = support::rbm_run(&ws, &["add", "--list", "toolbox"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let shown = stdout(&output);
    assert!(shown.contains(r#""name": "toolbox""#), "{shown}");
    assert!(!shown.contains("demo"), "{shown}");

    // One that is not there is refused as the wizard refuses it, and nothing
    // comes out.
    let output = support::rbm_run(&ws, &["add", "--list", "nope"]);
    assert_eq!(Some(101), output.status.code());
    assert_eq!("", stdout(&output));
    assert!(
        stderr(&output).contains("package 'nope' is not installed in this workspace"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn with_yes_a_service_is_written_without_a_question() {
    let (_temp, ws, log) = workspace();

    // The launch file by name, with the argument that has no default given,
    // and the one that has one left to the launch file.
    let output = support::rbm_run(
        &ws,
        &[
            "add",
            "demo",
            "--launch",
            "talker.launch.xml",
            "--argument",
            "period:=fast",
            "--yes",
        ],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stderr(&output);
    assert!(text.contains("Finished wrote 1 service(s) to"), "{text}");
    // Not a question, nor a row of the defaults under one.
    for absent in [
        "all defaults",
        "choose how to run it",
        "Write them to",
        "unit_name",
    ] {
        assert!(!text.contains(absent), "{absent}: {text}");
    }
    assert_eq!(
        commands_of(&ws),
        ["ros2 launch demo talker.launch.xml period:=fast"]
    );
    assert!(
        std::fs::read_to_string(ws.join("rbm.toml"))
            .unwrap()
            .ends_with(concat!(
                "[[services]]\n",
                "name = \"demo\"\n",
                "command = \"ros2 launch demo talker.launch.xml period:=fast\"\n",
                "description = \"demo\"\n",
            )),
        "{}",
        std::fs::read_to_string(ws.join("rbm.toml")).unwrap()
    );
    assert_eq!(
        "launch demo talker.launch.xml --show-args\n",
        std::fs::read_to_string(&log).unwrap()
    );

    // An executable by name, with the name and the description of the
    // service said, and a parameter and the parameter file of the package.
    let params = ws.join("install/demo/share/demo/config/params.yaml");
    let output = support::rbm_run(
        &ws,
        &[
            "add",
            "demo",
            "--run",
            "listener",
            "--param",
            "rate:=10",
            "--params-file",
            "params.yaml",
            "--name",
            "listener-node",
            "--description",
            "Listens to the talker",
            "--yes",
        ],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        commands_of(&ws),
        [
            "ros2 launch demo talker.launch.xml period:=fast".to_string(),
            format!(
                "ros2 run demo listener --ros-args -p rate:=10 --params-file {}",
                params.display()
            ),
        ]
    );
    assert!(
        std::fs::read_to_string(ws.join("rbm.toml"))
            .unwrap()
            .ends_with(&format!(
                "name = \"listener-node\"\ncommand = \"ros2 run demo listener --ros-args -p rate:=10 --params-file {}\"\ndescription = \"Listens to the talker\"\n",
                params.display()
            )),
        "{}",
        std::fs::read_to_string(ws.join("rbm.toml")).unwrap()
    );
}

#[test]
fn with_yes_what_has_no_default_is_refused_and_nothing_is_written() {
    let (_temp, ws, _log) = workspace();
    let before = std::fs::read_to_string(ws.join("rbm.toml")).unwrap();
    let file = || std::fs::read_to_string(ws.join("rbm.toml")).unwrap();

    // The argument `period` has no default, and nobody is there to give it.
    let output = support::rbm_run(
        &ws,
        &["add", "demo", "--launch", "talker.launch.xml", "--yes"],
    );
    assert_eq!(Some(101), output.status.code());
    let text = stderr(&output);
    assert!(
        text.contains("argument `period` of talker.launch.xml has no default"),
        "{text}"
    );
    assert!(
        text.contains("help: give it with `--argument period:=value`"),
        "{text}"
    );
    assert_eq!(before, file());

    // `--yes` without a package to add: nobody would say which one.
    let output = support::rbm_run(&ws, &["add", "--yes"]);
    assert_eq!(Some(101), output.status.code());
    assert!(
        stderr(&output)
            .contains("`--yes` needs a package: `rbm add PACKAGE --yes`, or `--all-packages`"),
        "{}",
        stderr(&output)
    );

    // A way the package does not have, with what it does have.
    let output = support::rbm_run(
        &ws,
        &["add", "demo", "--launch", "other.launch.xml", "--yes"],
    );
    assert_eq!(Some(101), output.status.code());
    let text = stderr(&output);
    assert!(
        text.contains("there is no launch file 'other.launch.xml' in demo"),
        "{text}"
    );
    assert!(
        text.contains("help: the launch files are: talker.launch.xml"),
        "{text}"
    );
    let output = support::rbm_run(&ws, &["add", "demo", "--run", "lister", "--yes"]);
    assert_eq!(Some(101), output.status.code());
    assert!(
        stderr(&output)
            .contains("help: did you mean `listener`? the executables are: listener, talker"),
        "{}",
        stderr(&output)
    );

    // A parameter file that is not the package's, and a parameter that is not
    // `key:=value`.
    let output = support::rbm_run(
        &ws,
        &[
            "add",
            "demo",
            "--run",
            "listener",
            "--params-file",
            "other.yaml",
            "--yes",
        ],
    );
    assert_eq!(Some(101), output.status.code());
    let text = stderr(&output);
    assert!(
        text.contains("`other.yaml` is not a parameter file of demo"),
        "{text}"
    );
    assert!(
        text.contains("help: the parameter files are: params.yaml"),
        "{text}"
    );
    let output = support::rbm_run(
        &ws,
        &[
            "add", "demo", "--run", "listener", "--param", "rate", "--yes",
        ],
    );
    assert_eq!(Some(101), output.status.code());
    assert!(
        stderr(&output).contains("`--param rate` is not `name:=value`"),
        "{}",
        stderr(&output)
    );

    // A name that cannot be one of a unit.
    let output = support::rbm_run(
        &ws,
        &[
            "add", "demo", "--run", "listener", "--name", "bad name", "--yes",
        ],
    );
    assert_eq!(Some(101), output.status.code());
    assert!(
        stderr(&output).contains("`bad name` is not a name for a unit:"),
        "{}",
        stderr(&output)
    );
    assert_eq!(before, file());
}

#[test]
fn with_yes_a_service_that_is_in_the_file_already_is_replaced_only_when_told_to() {
    let (_temp, ws, _log) = workspace();
    let file = || std::fs::read_to_string(ws.join("rbm.toml")).unwrap();

    // The first way of `toolbox`, with every default.
    let output = support::rbm_run(&ws, &["add", "toolbox", "--yes"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(commands_of(&ws), ["ros2 run toolbox toolbox"]);

    // Under that name again: refused, as nobody said to overwrite it.
    let output = support::rbm_run(
        &ws,
        &[
            "add",
            "demo",
            "--run",
            "listener",
            "--name",
            "toolbox-toolbox",
            "--yes",
        ],
    );
    assert_eq!(Some(101), output.status.code());
    let text = stderr(&output);
    assert!(
        text.contains("`toolbox-toolbox` is in the file already"),
        "{text}"
    );
    assert!(
        text.contains("help: pass `--replace` to overwrite it, or `--name` another"),
        "{text}"
    );
    assert_eq!(commands_of(&ws), ["ros2 run toolbox toolbox"]);

    // With `--replace`: what rbm works out is written, and whatever else the
    // file says of the service stays.
    std::fs::write(
        ws.join("rbm.toml"),
        format!("{}start = \"manual\"\n", file()),
    )
    .unwrap();
    let output = support::rbm_run(
        &ws,
        &[
            "add",
            "demo",
            "--run",
            "listener",
            "--name",
            "toolbox-toolbox",
            "--description",
            "Listens",
            "--replace",
            "--yes",
        ],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        text_of(&output).contains("toolbox-toolbox, replacing what the file has"),
        "{}",
        text_of(&output)
    );
    assert!(
        file().ends_with(concat!(
            "name = \"toolbox-toolbox\"\n",
            "command = \"ros2 run demo listener\"\n",
            "description = \"Listens\"\n",
            "start = \"manual\"\n",
        )),
        "{}",
        file()
    );
}

#[test]
fn with_yes_every_package_takes_its_defaults() {
    let (_temp, ws, _log) = beside_ros(true);
    let file = || std::fs::read_to_string(ws.join("rbm.toml")).unwrap();

    // `demo` has an argument without a default: the first refusal stops the
    // run, with the file as it was.
    let before = file();
    let output = support::rbm_run(&ws, &["add", "--all-packages", "--external", "--yes"]);
    assert_eq!(Some(101), output.status.code());
    assert!(
        stderr(&output).contains("argument `period` of talker.launch.xml has no default"),
        "{}",
        stderr(&output)
    );
    assert_eq!(before, file());

    // Without that launch file every package takes its first way and its
    // default name.
    std::fs::remove_file(ws.join("install/demo/share/demo/launch/talker.launch.xml")).unwrap();
    let output = support::rbm_run(&ws, &["add", "--all-packages", "--external", "--yes"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("Finished wrote 3 service(s) to"),
        "{}",
        stderr(&output)
    );
    assert_eq!(
        commands_of(&ws),
        [
            "ros2 run demo listener",
            "ros2 run toolbox toolbox",
            "ros2 launch foxglove_bridge foxglove_bridge_launch.xml",
        ]
    );
    let written = file();

    // What is in the file already is passed over, with a note for each.
    let output = support::rbm_run(&ws, &["add", "--all-packages", "--external", "--yes"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stderr(&output);
    for name in ["demo-listener", "toolbox-toolbox", "foxglove-bridge"] {
        assert!(
            text.contains(&format!("skipping {name}, which is in the file already")),
            "{text}"
        );
    }
    assert!(text.contains("nothing to add"), "{text}");
    assert_eq!(written, file());

    // With `--replace` they are written again.
    let output = support::rbm_run(
        &ws,
        &["add", "--all-packages", "--external", "--replace", "--yes"],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("Finished wrote 3 service(s) to"),
        "{}",
        stderr(&output)
    );
    assert_eq!(written, file());
}

#[test]
fn a_ros1_package_is_added_without_a_question_too() {
    let (temp, ws, log) = ros1_workspace();

    let output = support::rbm_run(
        &ws,
        &[
            "add",
            "demo",
            "--launch",
            "talker.launch",
            "--argument",
            "plain:=on",
            "--yes",
        ],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    // The two arguments that have defaults are left to the launch file.
    assert_eq!(commands_of(&ws), ["roslaunch demo talker.launch plain:=on"]);
    assert_eq!(
        "list\n--ros-args demo talker.launch\n",
        std::fs::read_to_string(&log).unwrap()
    );

    // `rosrun` takes no parameters on the command line of a node.
    let output = support::rbm_run(
        &ws,
        &[
            "add", "demo", "--run", "talker", "--param", "rate:=10", "--yes",
        ],
    );
    assert_eq!(Some(101), output.status.code());
    assert!(
        stderr(&output).contains("`rosrun` takes no parameters"),
        "{}",
        stderr(&output)
    );
    drop(temp);
}

#[test]
fn a_way_given_on_the_command_line_is_not_asked_for() {
    let (_temp, ws, _log) = workspace();

    // Without `--yes` the wizard asks the rest, here with nobody to answer;
    // but not how to run it. The parameters and the parameter file have the
    // rows under them, as each has a default to take.
    let output = support::rbm_run(&ws, &["add", "demo", "--run", "listener"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stderr(&output);
    assert!(!text.contains("choose how to run it"), "{text}");
    assert!(
        text.contains("param:\n  all defaults of this package\nparam:\n"),
        "{text}"
    );
    assert!(
        text.contains(concat!(
            "[demo] a parameter file for it?\n",
            "  [0] none\n",
            "  [1] params.yaml\n",
            "  [2] all defaults of this package\n",
        )),
        "{text}"
    );
    assert_eq!(commands_of(&ws), ["ros2 run demo listener"]);
}
