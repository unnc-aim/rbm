//! `rbm build` against a `colcon` and a `catkin` that only write down what
//! they were asked, where, and what their shell was given first: a build is
//! `colcon build --packages-select`, or `catkin build --no-deps` where catkin
//! keeps the workspace, over the packages the services run, in the directory
//! of each service, with the setup scripts from outside sourced first.

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Output;

/// A workspace as `rbm init` writes it for a robot, with sources under `src/`
/// and under a directory of their own, and a submodule with sources of its own.
struct Fixture {
    temp: tempfile::TempDir,
    colcon: PathBuf,
    catkin: PathBuf,
    log: PathBuf,
    catkin_log: PathBuf,
    robot: PathBuf,
    perception: PathBuf,
}

/// A package of the sources, as colcon finds it: by the name in its manifest.
fn package(directory: &Path, name: &str) {
    std::fs::create_dir_all(directory).unwrap();
    std::fs::write(
        directory.join("package.xml"),
        format!("<package><name>{name}</name></package>"),
    )
    .unwrap();
}

fn fixture() -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    let bin = path.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    // A stand-in for a build tool: it writes down where it runs, what its
    // shell was given first, and what it was asked, and exits as told.
    let stand_in = |name: &str, log: &Path| {
        std::fs::write(log, "").unwrap();
        let program = bin.join(name);
        std::fs::write(
            &program,
            format!(
                r#"#!/bin/sh
{{
  printf 'cwd=%s\n' "$PWD"
  printf 'from_setup=%s\n' "$FROM_SETUP"
  for argument in "$@"; do printf 'arg=%s\n' "$argument"; done
}} >> '{}'
exit "${{{}_EXIT:-0}}"
"#,
                log.display(),
                name.to_uppercase()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        program
    };
    let log = path.join("colcon.log");
    let colcon = stand_in("colcon", &log);
    let catkin_log = path.join("catkin.log");
    let catkin = stand_in("catkin", &catkin_log);

    // A source script from outside the workspace, which says so.
    let ros = path.join("ros");
    std::fs::create_dir_all(&ros).unwrap();
    std::fs::write(ros.join("setup.bash"), "export FROM_SETUP=sourced\n").unwrap();

    let robot = path.join("robot");
    package(&robot.join("src/demo"), "demo");
    package(&robot.join("ws/src/driver"), "driver");
    std::fs::write(
        robot.join("rbm.toml"),
        format!(
            "submodules = [\"perception\"]\n\n\
             [default]\nsource_scripts = [\"{}\", \"{}/missing/setup.bash\", \"install/setup.bash\"]\n\n\
             [[services]]\nname = \"talker\"\ncommand = \"ros2 launch demo talker.launch.xml\"\n\n\
             [[services]]\nname = \"listener\"\ncommand = \"ROS_LOG_DIR=logs ros2 run demo listener\"\n\n\
             [[services]]\nname = \"bridge\"\ncommand = \"ros2 launch foxglove_bridge foxglove_bridge_launch.xml\"\n\n\
             [[services]]\nname = \"driver\"\ncommand = \"cd ws && rosrun driver node\"\n\n\
             [[services]]\nname = \"logger\"\ncommand = \"python3 log.py\"\n",
            ros.join("setup.bash").display(),
            ros.display()
        ),
    )
    .unwrap();
    let perception = robot.join("perception");
    package(&perception.join("src/vision"), "vision");
    std::fs::write(
        perception.join("rbm.toml"),
        format!(
            "[default]\nsource_scripts = [\"{}\"]\n\n\
             [[services]]\nname = \"detection\"\ncommand = \"ros2 run vision detect\"\n",
            ros.join("setup.bash").display()
        ),
    )
    .unwrap();
    Fixture {
        temp,
        colcon,
        catkin,
        log,
        catkin_log,
        robot,
        perception,
    }
}

impl Fixture {
    /// Run `rbm build` in `directory`, with the stand-ins in place of colcon
    /// and catkin, exiting with `code` when given.
    fn build(&self, directory: &Path, arguments: &[&str], code: Option<i32>) -> Output {
        let mut command = support::program();
        command
            .env("RBM_COLCON", &self.colcon)
            .env("RBM_CATKIN", &self.catkin)
            .args(["build"])
            .args(arguments)
            .current_dir(directory)
            .stdin(std::process::Stdio::null());
        if let Some(code) = code {
            command.env("COLCON_EXIT", code.to_string());
            command.env("CATKIN_EXIT", code.to_string());
        }
        command.output().unwrap()
    }

    /// What a tool was asked, each argument and where, in order: colcon from
    /// its log, catkin from `catkin`.
    fn asked_in(log: &Path) -> Vec<String> {
        std::fs::read_to_string(log)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn asked(&self) -> Vec<String> {
        Self::asked_in(&self.log)
    }

    fn asked_catkin(&self) -> Vec<String> {
        Self::asked_in(&self.catkin_log)
    }

    /// Make `robot` a workspace catkin keeps: `.catkin_tools` is there, as
    /// `catkin config` leaves it.
    fn with_catkin(&self) {
        std::fs::create_dir_all(self.robot.join(".catkin_tools")).unwrap();
    }
}

fn text(output: &Output) -> String {
    format!("{}{}", support::stdout(output), support::stderr(output))
}

fn shown(path: &Path) -> String {
    path.display().to_string()
}

#[test]
fn a_service_builds_the_package_it_runs_where_it_runs() {
    let fixture = fixture();
    let robot = &fixture.robot;
    let output = fixture.build(robot, &["talker", "listener.service", "driver"], None);
    assert!(output.status.success(), "{}", text(&output));

    // Two services on one package: the package named once. Every service of
    // the file runs where the file is, so the third joins the same build, the
    // packages in the order they were named. The source script from outside is
    // sourced first, the one of the workspace is not, as it is what the build
    // is about to make.
    assert_eq!(
        vec![
            format!("cwd={}", shown(robot)),
            "from_setup=sourced".into(),
            "arg=build".into(),
            "arg=--packages-select".into(),
            "arg=demo".into(),
            "arg=driver".into(),
        ],
        fixture.asked()
    );
    let said = text(&output);
    assert!(
        said.contains(&format!("Building demo, driver in {}", shown(robot))),
        "{said}"
    );
    // A source script from outside that is not there is said, and left out,
    // once per build; the one of the workspace is not, as it is what the build
    // makes.
    assert!(
        said.contains(&format!(
            "source script not found: {}; building without it",
            shown(&robot.parent().unwrap().join("ros/missing/setup.bash"))
        )),
        "{said}"
    );
    assert_eq!(1, said.matches("source script not found").count(), "{said}");
    assert!(!said.contains("install/setup.bash"), "{said}");
}

#[test]
fn what_follows_the_dash_dash_goes_to_colcon_as_it_is() {
    let fixture = fixture();
    let output = fixture.build(
        &fixture.robot,
        &[
            "talker",
            "--",
            "--symlink-install",
            "--executor",
            "sequential",
        ],
        None,
    );
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        [
            "arg=build",
            "arg=--packages-select",
            "arg=demo",
            "arg=--symlink-install",
            "arg=--executor",
            "arg=sequential",
        ],
        fixture.asked()[2..]
    );

    // A selection passed on to colcon would leave the services out, so it is
    // refused before anything runs.
    std::fs::write(&fixture.log, "").unwrap();
    let refused = fixture.build(
        &fixture.robot,
        &["talker", "--", "--packages-select", "demo"],
        None,
    );
    assert!(!refused.status.success());
    let said = text(&refused);
    assert!(
        said.contains("`--packages-select` after `--` leaves out the services named"),
        "{said}"
    );
    assert!(
        said.contains("name services, or pass `--packages-select` to colcon: not both"),
        "{said}"
    );
    assert_eq!(Vec::<String>::new(), fixture.asked());
}

#[test]
fn the_exit_status_of_colcon_is_rbm_s() {
    let fixture = fixture();
    let output = fixture.build(&fixture.robot, &["talker"], Some(3));
    assert_eq!(Some(3), output.status.code());
    assert_eq!(
        1,
        fixture
            .asked()
            .iter()
            .filter(|line| *line == "arg=build")
            .count()
    );

    // Nothing is run after a build that failed: the submodule's, which comes
    // next, is left out.
    std::fs::write(&fixture.log, "").unwrap();
    let failed = fixture.build(&fixture.robot, &["detection", "talker"], Some(1));
    assert_eq!(Some(1), failed.status.code());
    assert_eq!(
        1,
        fixture
            .asked()
            .iter()
            .filter(|line| *line == "arg=build")
            .count()
    );
}

#[test]
fn a_dry_run_lists_what_would_run() {
    let fixture = fixture();
    let robot = &fixture.robot;
    let output = fixture.build(robot, &["talker", "driver", "--dry-run"], None);
    assert!(output.status.success(), "{}", text(&output));
    let said = text(&output);
    assert!(
        said.contains(&format!(
            "Planned `{} build --packages-select demo driver` in {}",
            shown(&fixture.colcon),
            shown(robot)
        )),
        "{said}"
    );
    assert!(
        said.contains(&format!(
            "after sourcing {}",
            shown(&robot.parent().unwrap().join("ros/setup.bash"))
        )),
        "{said}"
    );
    // A service of the submodule is built there, after the workspace.
    let output = fixture.build(robot, &["detection", "--dry-run"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains(&format!(
            "Planned `{} build --packages-select vision` in {}",
            shown(&fixture.colcon),
            shown(&fixture.perception)
        )),
        "{}",
        text(&output)
    );
    assert_eq!(Vec::<String>::new(), fixture.asked());
}

#[test]
fn a_service_that_runs_no_package_of_its_workspace_stops_the_build_first() {
    let fixture = fixture();
    let robot = &fixture.robot;

    // A command that names no package at all.
    let logger = fixture.build(robot, &["logger"], None);
    assert!(!logger.status.success());
    let said = text(&logger);
    assert!(
        said.contains("`logger` runs no ROS package: `python3 log.py`"),
        "{said}"
    );
    assert!(
        said.contains(&format!(
            "run `rbm build` in {} for every package there",
            shown(robot)
        )),
        "{said}"
    );

    // A package that comes from elsewhere, as from the ROS installation:
    // colcon would only warn that it knows nothing of it.
    let bridge = fixture.build(robot, &["bridge"], None);
    assert!(!bridge.status.success());
    let said = text(&bridge);
    assert!(
        said.contains(&format!(
            "foxglove_bridge, which `bridge` runs, is not a package of {}",
            shown(robot)
        )),
        "{said}"
    );
    assert!(
        said.contains("`rbm build` builds every package of the workspace"),
        "{said}"
    );

    // A service that is not there at all, and one that comes last: nothing
    // runs before everything is settled.
    let unknown = fixture.build(robot, &["talker", "nobody"], None);
    assert!(!unknown.status.success());
    assert_eq!(Vec::<String>::new(), fixture.asked());
}

#[test]
fn without_a_service_every_workspace_of_the_tree_is_built_whole() {
    let fixture = fixture();
    let robot = &fixture.robot;
    let perception = &fixture.perception;

    // From anywhere inside the tree: this workspace first, then what it
    // registers, with every package of each.
    let output = fixture.build(&robot.join("src"), &[], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        vec![
            format!("cwd={}", shown(robot)),
            "from_setup=sourced".into(),
            "arg=build".into(),
            format!("cwd={}", shown(perception)),
            "from_setup=sourced".into(),
            "arg=build".into(),
        ],
        fixture.asked()
    );
    let said = text(&output);
    assert!(
        said.contains(&format!("Building every package in {}", shown(robot))),
        "{said}"
    );

    // From inside the submodule, its own tree is what is in reach: itself, as
    // it registers nothing.
    std::fs::write(&fixture.log, "").unwrap();
    let output = fixture.build(&perception.join("src"), &[], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        vec![
            format!("cwd={}", shown(perception)),
            "from_setup=sourced".into(),
            "arg=build".into(),
        ],
        fixture.asked()
    );
    // A service of the workspace above can still be named from there, and is
    // built where it runs.
    std::fs::write(&fixture.log, "").unwrap();
    let output = fixture.build(&perception.join("src"), &["detection", "talker"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        vec![
            format!("cwd={}", shown(perception)),
            "from_setup=sourced".into(),
            "arg=build".into(),
            "arg=--packages-select".into(),
            "arg=vision".into(),
            format!("cwd={}", shown(robot)),
            "from_setup=sourced".into(),
            "arg=build".into(),
            "arg=--packages-select".into(),
            "arg=demo".into(),
        ],
        fixture.asked()
    );

    // A source script that is not there is said once per build, however many
    // services share it.
    std::fs::write(&fixture.log, "").unwrap();
    let output = fixture.build(robot, &["talker", "listener"], None);
    assert!(
        text(&output).matches("source script not found").count() == 1,
        "{}",
        text(&output)
    );
}

#[test]
fn a_workspace_of_catkin_is_built_with_catkin() {
    let fixture = fixture();
    let robot = &fixture.robot;
    let perception = &fixture.perception;
    fixture.with_catkin();

    // The packages the services run, and nothing they depend on, as catkin
    // takes them: after --no-deps, in the order they were named.
    let output = fixture.build(robot, &["talker", "driver"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        vec![
            format!("cwd={}", shown(robot)),
            "from_setup=sourced".into(),
            "arg=build".into(),
            "arg=--no-deps".into(),
            "arg=demo".into(),
            "arg=driver".into(),
        ],
        fixture.asked_catkin()
    );
    assert_eq!(Vec::<String>::new(), fixture.asked());
    let said = text(&output);
    assert!(
        said.contains(&format!("Building demo, driver in {}", shown(robot))),
        "{said}"
    );

    // What follows `--` goes to catkin as it is: a selection of colcon's is
    // no conflict there, since catkin has it as a package to build.
    std::fs::write(&fixture.catkin_log, "").unwrap();
    let output = fixture.build(
        robot,
        &["talker", "--", "--packages-select", "demo", "--no-status"],
        None,
    );
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        [
            "arg=build",
            "arg=--no-deps",
            "arg=demo",
            "arg=--packages-select",
            "arg=demo",
            "arg=--no-status",
        ],
        fixture.asked_catkin()[2..]
    );

    // The directory catkin keeps is what says so: the submodule, without
    // one, is built with colcon, whichever comes first.
    std::fs::write(&fixture.catkin_log, "").unwrap();
    let output = fixture.build(robot, &["talker", "detection"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        vec!["arg=build", "arg=--no-deps", "arg=demo"],
        fixture.asked_catkin()[2..]
    );
    assert_eq!(
        vec!["arg=build", "arg=--packages-select", "arg=vision"],
        fixture.asked()[2..]
    );

    // The exit status of either is rbm's, and a build that failed stops there.
    std::fs::write(&fixture.catkin_log, "").unwrap();
    std::fs::write(&fixture.log, "").unwrap();
    let output = fixture.build(robot, &["talker", "detection"], Some(3));
    assert_eq!(Some(3), output.status.code());
    assert_eq!(
        1,
        fixture
            .asked_catkin()
            .iter()
            .filter(|line| *line == "arg=build")
            .count()
    );
    assert_eq!(Vec::<String>::new(), fixture.asked());
    std::fs::write(&fixture.catkin_log, "").unwrap();
    std::fs::write(&fixture.log, "").unwrap();
    let output = fixture.build(robot, &[], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(vec!["arg=build"], fixture.asked_catkin()[2..]);
    assert_eq!(vec!["arg=build"], fixture.asked()[2..]);
    let said = text(&output);
    assert!(
        said.contains(&format!("Building every package in {}", shown(robot))),
        "{said}"
    );
    assert!(
        said.contains(&format!("Building every package in {}", shown(perception))),
        "{said}"
    );

    // A dry run lists the command of catkin, and what would be sourced.
    std::fs::write(&fixture.catkin_log, "").unwrap();
    let output = fixture.build(robot, &["talker", "--dry-run"], None);
    assert!(output.status.success(), "{}", text(&output));
    let said = text(&output);
    assert!(
        said.contains(&format!(
            "Planned `{} build --no-deps demo` in {}",
            shown(&fixture.catkin),
            shown(robot)
        )),
        "{said}"
    );
    assert_eq!(Vec::<String>::new(), fixture.asked_catkin());
}

#[test]
fn a_machine_without_catkin_is_told_so_before_anything_is_run() {
    let fixture = fixture();
    fixture.with_catkin();
    let nowhere = fixture.temp.path().join("nowhere/catkin");
    let output = support::program()
        .env("RBM_CATKIN", &nowhere)
        .args(["build", "talker"])
        .current_dir(&fixture.robot)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    let said = text(&output);
    assert!(
        said.contains(&format!("{} is not on this machine", shown(&nowhere))),
        "{said}"
    );
    assert!(
        said.contains("install catkin_tools, or source the setup scripts of ROS first"),
        "{said}"
    );
    assert!(!said.contains("Building"), "{said}");
}

#[test]
fn a_machine_without_colcon_is_told_so_before_anything_is_run() {
    let fixture = fixture();
    let nowhere = fixture.temp.path().join("nowhere/colcon");
    let output = support::program()
        .env("RBM_COLCON", &nowhere)
        .args(["build", "talker"])
        .current_dir(&fixture.robot)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    let said = text(&output);
    assert!(
        said.contains(&format!("{} is not on this machine", shown(&nowhere))),
        "{said}"
    );
    assert!(
        said.contains("install colcon, or source the setup scripts of ROS first"),
        "{said}"
    );
    assert!(!said.contains("Building"), "{said}");
    assert_eq!(Vec::<String>::new(), fixture.asked());
}

#[test]
fn a_verbose_build_shows_the_shell_that_sources_and_runs() {
    let fixture = fixture();
    let output = fixture.build(&fixture.robot, &["talker", "--verbose"], None);
    assert!(output.status.success(), "{}", text(&output));
    let said = text(&output);
    assert!(said.contains("exec \"$@\""), "{said}");
    assert!(
        said.contains(&format!(
            "rbm {} build --packages-select demo",
            shown(&fixture.colcon)
        )),
        "{said}"
    );

    // The same for catkin, where it keeps the workspace.
    fixture.with_catkin();
    let output = fixture.build(&fixture.robot, &["talker", "--verbose"], None);
    assert!(output.status.success(), "{}", text(&output));
    let said = text(&output);
    assert!(
        said.contains(&format!(
            "rbm {} build --no-deps demo",
            shown(&fixture.catkin)
        )),
        "{said}"
    );
}
