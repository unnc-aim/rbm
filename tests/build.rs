//! `rbm build` against a `colcon` and a `catkin` that only write down what
//! they were asked, where, and what their shell was given first: a build is
//! `colcon build --packages-select`, or `catkin build --no-deps` where catkin
//! keeps the workspace, over the packages the services run, in the directory
//! of each service, with the setup scripts from outside sourced first. The
//! same before `rbm install --build`, `apply --build`, `start --build` and
//! `restart --build`, against a `systemctl` that writes down what it was asked
//! and keeps it: what runs the packages a build is about to replace is stopped
//! before it, asked or told, and started again after it.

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
    units: PathBuf,
    systemctl: PathBuf,
    systemd_log: PathBuf,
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
    // shell was given first, and what it was asked, leaves the setup script a
    // service is installed from, as a build does, and exits as told.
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
status="${{{}_EXIT:-0}}"
[ "$status" != 0 ] || {{ mkdir -p install && : > install/setup.bash; }}
exit "$status"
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
    let units = path.join("units");
    std::fs::write(
        robot.join("rbm.toml"),
        format!(
            "submodules = [\"perception\"]\n\n\
             [systemd]\nunit_dir = \"{}\"\n\n\
             [default]\nsource_scripts = [\"{}\", \"{}/missing/setup.bash\", \"install/setup.bash\"]\n\n\
             [[services]]\nname = \"talker\"\ncommand = \"ros2 launch demo talker.launch.xml\"\n\n\
             [[services]]\nname = \"listener\"\ncommand = \"ROS_LOG_DIR=logs ros2 run demo listener\"\n\n\
             [[services]]\nname = \"bridge\"\ncommand = \"ros2 launch foxglove_bridge foxglove_bridge_launch.xml\"\n\n\
             [[services]]\nname = \"driver\"\ncommand = \"cd ws && rosrun driver node\"\n\n\
             [[services]]\nname = \"logger\"\ncommand = \"python3 log.py\"\n",
            units.display(),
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
            "[systemd]\nunit_dir = \"{}\"\n\n\
             [default]\nsource_scripts = [\"{}\"]\n\n\
             [[services]]\nname = \"detection\"\ncommand = \"ros2 run vision detect\"\n",
            units.display(),
            ros.join("setup.bash").display()
        ),
    )
    .unwrap();
    // A stand-in for `systemctl`, for the commands that put the unit files of
    // the workspace in place; it keeps what it is asked, as a stop before a
    // build is seen by what starts the service again.
    let systemd_log = path.join("systemctl.log");
    support::keeping_systemctl(path, &systemd_log);
    let systemctl = path.join("systemctl");
    Fixture {
        temp,
        colcon,
        catkin,
        log,
        catkin_log,
        robot,
        perception,
        units,
        systemctl,
        systemd_log,
    }
}

impl Fixture {
    /// Run `rbm build` in `directory`, with the stand-ins in place of colcon
    /// and catkin, exiting with `code` when given.
    fn build(&self, directory: &Path, arguments: &[&str], code: Option<i32>) -> Output {
        let mut all = vec!["build"];
        all.extend(arguments);
        self.run(directory, &all, code)
    }

    /// Run `rbm` in `directory`, with the stand-ins in place of `systemctl`,
    /// colcon and catkin, the build tools exiting with `code` when given: a
    /// command that needs root then runs as whoever runs the test. Without a
    /// terminal, as a script runs it: what runs the packages a build is about
    /// to replace is left running there, and said.
    fn run(&self, directory: &Path, arguments: &[&str], code: Option<i32>) -> Output {
        let mut command = support::unattended();
        command
            .env("RBM_SYSTEMCTL", &self.systemctl)
            .env("RBM_COLCON", &self.colcon)
            .env("RBM_CATKIN", &self.catkin)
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

    /// What `systemctl` is told of the units from now on, each as
    /// `(unit, active, enabled)`.
    fn systemd_says(&self, units: &[(&str, &str, &str)]) {
        std::fs::write(
            support::states_file(&self.systemd_log),
            support::states_of(units),
        )
        .unwrap();
    }

    /// What the stand-in for `systemctl` was asked, one call per line.
    fn asked_systemd(&self) -> Vec<String> {
        Self::asked_in(&self.systemd_log)
    }

    /// Make the source script that is not there: a service of the workspace is
    /// installed only once every script it sources is, its own included.
    fn with_every_script(&self) {
        let directory = self.temp.path().join("ros/missing");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("setup.bash"), "export FROM_MISSING=1\n").unwrap();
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
    let output = support::unattended()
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
    let output = support::unattended()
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

/// The log of colcon and the one of `systemctl`, empty again.
fn cleared(fixture: &Fixture) {
    std::fs::write(&fixture.log, "").unwrap();
    std::fs::write(&fixture.systemd_log, "").unwrap();
}

/// The calls of `systemctl` other than the ones asking what it knows.
fn changes(fixture: &Fixture) -> Vec<String> {
    fixture
        .asked_systemd()
        .into_iter()
        .filter(|call| !call.starts_with("show "))
        .collect()
}

/// The logs empty again; the stand-in for `systemctl` keeps what it knows.
fn forgotten(fixture: &Fixture) {
    cleared(fixture);
}

#[test]
fn apply_builds_what_the_services_run_first_and_restarts_them_where_they_run() {
    let fixture = fixture();
    fixture.with_every_script();
    let robot = &fixture.robot;

    // Down and not in place: built as `rbm build` builds, then brought up.
    let output = fixture.run(robot, &["apply", "--build", "talker", "driver"], None);
    assert!(output.status.success(), "{}", text(&output));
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
    assert!(said.contains("Finished 2 started"), "{said}");
    assert!(
        changes(&fixture)
            .iter()
            .any(|call| call == "enable --now -- talker.service driver.service"),
        "{:?}",
        changes(&fixture)
    );

    // Up as the file wants it, with nothing in it changed, and built again: no
    // unit file is written, and what was built is restarted where it runs.
    fixture.systemd_says(&[
        ("talker.service", "active", "enabled"),
        ("driver.service", "active", "enabled"),
    ]);
    cleared(&fixture);
    let output = fixture.run(robot, &["apply", "-b", "talker"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        ["arg=build", "arg=--packages-select", "arg=demo"],
        fixture.asked()[2..]
    );
    assert_eq!(vec!["restart -- talker.service"], changes(&fixture));
    let said = text(&output);
    assert!(
        said.contains("Restarting talker.service: what it runs was built"),
        "{said}"
    );
    assert!(said.contains("Finished 0 started, 1 restarted"), "{said}");
}

#[test]
fn apply_built_without_a_service_restarts_what_runs_a_package_of_the_tree() {
    let fixture = fixture();
    fixture.with_every_script();
    let robot = &fixture.robot;
    let perception = &fixture.perception;

    // Everything built, in place and up.
    let output = fixture.run(robot, &["apply", "--build"], None);
    assert!(output.status.success(), "{}", text(&output));
    fixture.systemd_says(&[
        ("talker.service", "active", "enabled"),
        ("listener.service", "active", "enabled"),
        ("bridge.service", "active", "enabled"),
        ("driver.service", "active", "enabled"),
        ("logger.service", "active", "enabled"),
        ("detection.service", "active", "enabled"),
    ]);
    cleared(&fixture);

    // Every workspace of the tree is built whole, and every service in place
    // that runs a package of it is restarted; `bridge` and `logger` run none,
    // and are left as they are.
    let output = fixture.run(robot, &["apply", "--build"], None);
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
    assert_eq!(
        vec!["restart -- talker.service listener.service driver.service detection.service"],
        changes(&fixture)
    );
    let said = text(&output);
    assert!(
        said.contains(
            "Restarting talker.service listener.service driver.service detection.service: \
             what they run was built"
        ),
        "{said}"
    );
    assert!(
        said.contains("Finished 0 started, 4 restarted, 2 running already"),
        "{said}"
    );
}

#[test]
fn install_builds_first_and_starts_nothing() {
    let fixture = fixture();
    fixture.with_every_script();
    let robot = &fixture.robot;

    // Built as `rbm build` builds, and the unit files put in place as ever.
    let output = fixture.run(robot, &["install", "--build", "talker"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        ["arg=build", "arg=--packages-select", "arg=demo"],
        fixture.asked()[2..]
    );
    assert_eq!(vec!["daemon-reload"], changes(&fixture));
    let said = text(&output);
    assert!(
        said.contains(&format!("Building demo in {}", shown(robot))),
        "{said}"
    );
    assert!(
        said.contains("Finished 1 unit file in place, none started yet"),
        "{said}"
    );

    // A service with nothing to build is left out, with a note, and installed
    // all the same; so is one whose package comes from elsewhere.
    cleared(&fixture);
    let output = fixture.run(robot, &["install", "--build", "logger", "bridge"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(Vec::<String>::new(), fixture.asked());
    let said = text(&output);
    assert!(
        said.contains("note: nothing to build for logger, bridge"),
        "{said}"
    );
    assert!(said.contains("Finished 2 unit files in place"), "{said}");
}

#[test]
fn a_build_that_fails_stops_there_with_its_exit_status() {
    let fixture = fixture();
    let output = fixture.run(&fixture.robot, &["apply", "--build", "talker"], Some(1));
    assert_eq!(Some(1), output.status.code());
    assert_eq!(
        ["arg=build", "arg=--packages-select", "arg=demo"],
        fixture.asked()[2..]
    );
    // Nothing is put in place, and nothing is said of what would follow: the
    // manager was asked what runs only.
    assert_eq!(Vec::<String>::new(), changes(&fixture));
    assert_eq!(1, fixture.asked_systemd().len());
    assert!(!fixture.units.exists());
    assert!(!text(&output).contains("Finished"), "{}", text(&output));
}

#[test]
fn a_dry_run_plans_the_build_and_runs_nothing() {
    let fixture = fixture();
    fixture.with_every_script();
    let robot = &fixture.robot;
    fixture.run(robot, &["apply", "--build", "talker", "driver"], None);
    cleared(&fixture);

    // The build as `rbm build --dry-run` plans it, then the plan of `apply`;
    // nothing runs, neither the build nor the manager.
    let output = fixture.run(robot, &["apply", "--build", "talker", "--dry-run"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(Vec::<String>::new(), fixture.asked());
    assert_eq!(Vec::<String>::new(), fixture.asked_systemd());
    let said = text(&output);
    assert!(
        said.contains(&format!(
            "Planned `{} build --packages-select demo` in {}",
            shown(&fixture.colcon),
            shown(robot)
        )),
        "{said}"
    );
    assert!(
        said.contains("Finished dry run: nothing was changed"),
        "{said}"
    );
}

#[test]
fn the_run_as_root_after_the_build_builds_nothing_again() {
    let fixture = fixture();
    fixture.with_every_script();
    let robot = &fixture.robot;
    fixture.run(robot, &["apply", "--build", "talker", "driver"], None);
    fixture.systemd_says(&[
        ("talker.service", "active", "enabled"),
        ("driver.service", "active", "enabled"),
    ]);
    cleared(&fixture);

    // The mark of the build done is all the run as root is given beyond the
    // arguments: nothing is built again, and what was built is restarted.
    let output = fixture.run(robot, &["apply", "--build", "--built", "talker"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(Vec::<String>::new(), fixture.asked());
    assert_eq!(vec!["restart -- talker.service"], changes(&fixture));
    assert!(
        text(&output).contains("Restarting talker.service: what it runs was built"),
        "{}",
        text(&output)
    );

    // The mark alone belongs to nobody.
    let refused = fixture.run(robot, &["apply", "--built"], None);
    assert_eq!(Some(2), refused.status.code());
}

#[test]
fn restart_builds_what_the_services_run_first_and_restarts_them() {
    let fixture = fixture();
    let robot = &fixture.robot;

    // Built as `rbm build` builds, then restarted as ever.
    let output = fixture.run(robot, &["restart", "--build", "talker"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        ["arg=build", "arg=--packages-select", "arg=demo"],
        fixture.asked()[2..]
    );
    assert_eq!(vec!["restart -- talker.service"], changes(&fixture));
    let said = text(&output);
    assert!(
        said.contains(&format!("Building demo in {}", shown(robot))),
        "{said}"
    );
    assert!(said.contains("Restarting talker.service"), "{said}");

    // A service with nothing to build is left out, with a note, and restarted
    // all the same; a build that failed stops before anything is restarted.
    cleared(&fixture);
    let output = fixture.run(robot, &["restart", "-b", "logger"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(Vec::<String>::new(), fixture.asked());
    assert_eq!(vec!["restart -- logger.service"], changes(&fixture));
    assert!(
        text(&output).contains("note: nothing to build for logger"),
        "{}",
        text(&output)
    );
    cleared(&fixture);
    let output = fixture.run(robot, &["restart", "-b", "talker"], Some(2));
    assert_eq!(Some(2), output.status.code());
    assert_eq!(Vec::<String>::new(), changes(&fixture));
    assert!(!text(&output).contains("Restarting"), "{}", text(&output));
}

#[test]
fn start_builds_first_and_brings_up_again_what_runs_already() {
    let fixture = fixture();
    let robot = &fixture.robot;

    // Down: built as `rbm build` builds, then started as ever.
    let output = fixture.run(robot, &["start", "--build", "talker"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        ["arg=build", "arg=--packages-select", "arg=demo"],
        fixture.asked()[2..]
    );
    assert_eq!(vec!["start -- talker.service"], changes(&fixture));
    assert!(
        text(&output).contains("Starting talker.service"),
        "{}",
        text(&output)
    );

    // What is down is started; what was built and runs already is brought up
    // again, as what it runs is new; what had nothing to build and runs is
    // left alone, as by `start` without `--build`.
    fixture.systemd_says(&[
        ("talker.service", "active", "enabled"),
        ("listener.service", "inactive", "disabled"),
        ("logger.service", "active", "disabled"),
    ]);
    cleared(&fixture);
    let output = fixture.run(
        robot,
        &["start", "-b", "talker", "listener", "logger"],
        None,
    );
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        ["arg=build", "arg=--packages-select", "arg=demo"],
        fixture.asked()[2..]
    );
    assert_eq!(
        vec!["start -- listener.service", "restart -- talker.service"],
        changes(&fixture)
    );
    let said = text(&output);
    assert!(said.contains("Starting listener.service"), "{said}");
    assert!(
        said.contains("Restarting talker.service: what it runs was built"),
        "{said}"
    );
    assert!(said.contains("note: nothing to build for logger"), "{said}");
    assert!(said.contains("logger.service is running already"), "{said}");

    // Running already, every one, and built again: restarted, and nothing started.
    fixture.systemd_says(&[
        ("talker.service", "active", "enabled"),
        ("listener.service", "active", "enabled"),
    ]);
    cleared(&fixture);
    let output = fixture.run(robot, &["start", "-b", "talker", "listener"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        vec!["restart -- talker.service listener.service"],
        changes(&fixture)
    );
    let said = text(&output);
    assert!(
        said.contains("Restarting talker.service listener.service: what they run was built"),
        "{said}"
    );
    assert!(!said.contains("Starting"), "{said}");

    // Running already, with nothing to build: nothing is built, nothing runs
    // and no password is asked for.
    fixture.systemd_says(&[("logger.service", "active", "disabled")]);
    cleared(&fixture);
    let output = fixture.run(robot, &["start", "-b", "logger"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(Vec::<String>::new(), fixture.asked());
    assert_eq!(Vec::<String>::new(), changes(&fixture));
    let said = text(&output);
    assert!(said.contains("note: nothing to build for logger"), "{said}");
    assert!(
        said.contains("note: nothing to start: logger.service is running already"),
        "{said}"
    );
}

#[test]
fn start_built_without_a_service_brings_up_again_what_runs_a_package() {
    let fixture = fixture();
    let robot = &fixture.robot;
    fixture.systemd_says(&[
        ("talker.service", "active", "enabled"),
        ("listener.service", "active", "enabled"),
        ("bridge.service", "active", "enabled"),
        ("driver.service", "active", "enabled"),
        ("logger.service", "active", "enabled"),
        ("detection.service", "active", "enabled"),
    ]);

    // Every workspace of the tree is built whole, and every service of the
    // group that runs a package of it is brought up again; `bridge` and
    // `logger` run none, and are left as they are.
    let output = fixture.run(robot, &["start", "--build"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        2,
        fixture
            .asked()
            .iter()
            .filter(|line| *line == "arg=build")
            .count()
    );
    assert_eq!(
        vec!["restart -- talker.service listener.service driver.service detection.service"],
        changes(&fixture)
    );
    let said = text(&output);
    assert!(
        said.contains(
            "Restarting talker.service listener.service driver.service detection.service: \
             what they run was built"
        ),
        "{said}"
    );
    assert!(
        said.contains("note: bridge.service logger.service are running already"),
        "{said}"
    );
}

#[test]
fn the_run_as_root_after_a_build_brings_up_again_what_was_built() {
    let fixture = fixture();
    let robot = &fixture.robot;
    fixture.systemd_says(&[("talker.service", "active", "enabled")]);

    // The mark of the build done is all the run as root is given beyond the
    // arguments: nothing is built again, and what was built is brought up
    // again, by `start` as by `restart`.
    for verb in ["start", "restart"] {
        cleared(&fixture);
        let output = fixture.run(robot, &[verb, "--build", "--built", "talker"], None);
        assert!(output.status.success(), "{}", text(&output));
        assert_eq!(Vec::<String>::new(), fixture.asked());
        assert_eq!(vec!["restart -- talker.service"], changes(&fixture));
        assert!(
            text(&output).contains("Restarting talker.service"),
            "{}",
            text(&output)
        );
    }

    // A dry run plans the build and runs nothing, neither the build nor the manager.
    cleared(&fixture);
    let output = fixture.run(robot, &["restart", "--build", "talker", "--dry-run"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(Vec::<String>::new(), fixture.asked());
    assert_eq!(Vec::<String>::new(), fixture.asked_systemd());
    let said = text(&output);
    assert!(
        said.contains(&format!(
            "Planned `{} build --packages-select demo` in {}",
            shown(&fixture.colcon),
            shown(robot)
        )),
        "{said}"
    );
    assert!(said.contains("restart -- talker.service"), "{said}");
}

/// A terminal tall and wide enough for the question of a build and its rows.
const ASKED: &str = "24 110";

/// `rbm` in `directory` on a pseudo-terminal, the stand-ins in place and
/// `presses` pressed one after the other: what it showed, and how it ended.
fn asking(
    fixture: &Fixture,
    directory: &Path,
    arguments: &[&str],
    presses: &[support::Pressed<'_>],
) -> support::Shown {
    let (systemctl, colcon, catkin) = (
        fixture.systemctl.display().to_string(),
        fixture.colcon.display().to_string(),
        fixture.catkin.display().to_string(),
    );
    support::pressing(
        directory,
        &[
            ("RBM_SYSTEMCTL", &systemctl),
            ("RBM_COLCON", &colcon),
            ("RBM_CATKIN", &catkin),
        ],
        arguments,
        presses,
        Some(ASKED),
    )
}

/// What a run on a pseudo-terminal showed, without its escape sequences.
fn plain(shown: &support::Shown) -> String {
    support::plain(&String::from_utf8_lossy(&shown.bytes))
}

/// Where `part` starts in `said`: to compare the order of what was said.
fn at(said: &str, part: &str) -> usize {
    said.find(part)
        .unwrap_or_else(|| panic!("{part:?} is not in {said:?}"))
}

#[test]
fn on_a_terminal_a_build_asks_whether_to_stop_what_runs_the_packages_first() {
    if support::which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    use support::{DOWN, ENTER, ESC, SPACE};

    let fixture = fixture();
    let robot = fixture.robot.clone();
    let running = [
        ("talker.service", "active", "enabled"),
        ("listener.service", "active", "enabled"),
    ];
    fixture.systemd_says(&running);
    let some = [DOWN, ENTER].concat();
    let tick = [SPACE, ENTER].concat();

    // One question for both, which run the package about to be built; Enter
    // stops all of them, before the build, which is followed by their start.
    let shown = asking(
        &fixture,
        &robot,
        &["build", "talker"],
        &[support::Pressed {
            wait_for: Some("Stop them first?"),
            keys: ENTER,
        }],
    );
    let said = plain(&shown);
    assert_eq!(Some(0), shown.code, "{said:?}");
    assert!(
        said.contains("note: talker.service listener.service: they run what is about to be built"),
        "{said:?}"
    );
    assert!(
        said.contains("Stop them first? Stop all of them"),
        "{said:?}"
    );
    assert_eq!(
        vec![
            "stop -- talker.service listener.service",
            "start -- talker.service listener.service",
        ],
        changes(&fixture)
    );
    assert!(
        at(&said, "Stopping talker.service listener.service") < at(&said, "Building demo in"),
        "{said:?}"
    );
    assert!(
        at(&said, "Building demo in")
            < at(
                &said,
                "Starting talker.service listener.service: stopped for the build"
            ),
        "{said:?}"
    );

    // Some of them: which is asked again, and what was ticked confirmed once.
    forgotten(&fixture);
    let shown = asking(
        &fixture,
        &robot,
        &["build", "talker"],
        &[
            support::Pressed {
                wait_for: Some("Stop them first?"),
                keys: &some,
            },
            support::Pressed {
                wait_for: Some("Stop which of them first?"),
                keys: &tick,
            },
            support::Pressed {
                wait_for: Some("Stop talker.service first?"),
                keys: ENTER,
            },
        ],
    );
    let said = plain(&shown);
    assert_eq!(Some(0), shown.code, "{said:?}");
    assert!(said.contains("Stop which of them first?"), "{said:?}");
    assert!(said.contains("Stop talker.service first? yes"), "{said:?}");
    assert_eq!(
        vec!["stop -- talker.service", "start -- talker.service",],
        changes(&fixture)
    );

    // Said no to: asked again which, with what was ticked still ticked, so
    // that another one is added to them; then confirmed.
    forgotten(&fixture);
    let no = [DOWN, ENTER].concat();
    let one_more = [DOWN, SPACE, ENTER].concat();
    let shown = asking(
        &fixture,
        &robot,
        &["build", "talker"],
        &[
            support::Pressed {
                wait_for: Some("Stop them first?"),
                keys: &some,
            },
            support::Pressed {
                wait_for: Some("Stop which of them first?"),
                keys: &tick,
            },
            support::Pressed {
                wait_for: Some("Stop talker.service first?"),
                keys: &no,
            },
            support::Pressed {
                wait_for: Some("Stop which of them first?"),
                keys: &one_more,
            },
            support::Pressed {
                wait_for: Some("Stop talker.service listener.service first?"),
                keys: ENTER,
            },
        ],
    );
    let said = plain(&shown);
    assert_eq!(Some(0), shown.code, "{said:?}");
    assert!(
        said.contains("Stop talker.service listener.service first? yes"),
        "{said:?}"
    );
    assert_eq!(
        vec![
            "stop -- talker.service listener.service",
            "start -- talker.service listener.service",
        ],
        changes(&fixture)
    );

    // None of them: built as they run, and nothing stopped.
    forgotten(&fixture);
    let none = [DOWN, DOWN, ENTER].concat();
    let shown = asking(
        &fixture,
        &robot,
        &["build", "talker"],
        &[support::Pressed {
            wait_for: Some("Stop them first?"),
            keys: &none,
        }],
    );
    let said = plain(&shown);
    assert_eq!(Some(0), shown.code, "{said:?}");
    assert!(said.contains("Stop them first? Stop none"), "{said:?}");
    assert_eq!(Vec::<String>::new(), changes(&fixture));
    assert!(said.contains("Building demo in"), "{said:?}");

    // Cancelled: the command ends there, and nothing is built.
    forgotten(&fixture);
    let shown = asking(
        &fixture,
        &robot,
        &["build", "talker"],
        &[support::Pressed {
            wait_for: Some("Stop them first?"),
            keys: ESC,
        }],
    );
    let said = plain(&shown);
    assert_eq!(Some(130), shown.code, "{said:?}");
    assert_eq!(Vec::<String>::new(), changes(&fixture));
    assert_eq!(Vec::<String>::new(), fixture.asked());
    assert!(!said.contains("Building"), "{said:?}");

    // One running: asked of it alone, with the two rows.
    forgotten(&fixture);
    fixture.systemd_says(&[("listener.service", "active", "enabled")]);
    let shown = asking(
        &fixture,
        &robot,
        &["build", "talker"],
        &[support::Pressed {
            wait_for: Some("Stop it first?"),
            keys: ENTER,
        }],
    );
    let said = plain(&shown);
    assert_eq!(Some(0), shown.code, "{said:?}");
    assert!(
        said.contains("note: listener.service: it runs what is about to be built"),
        "{said:?}"
    );
    assert!(said.contains("Stop it first? Stop it first"), "{said:?}");
    assert_eq!(
        vec!["stop -- listener.service", "start -- listener.service"],
        changes(&fixture)
    );

    // Nothing that runs it is running: no question.
    forgotten(&fixture);
    fixture.systemd_says(&[]);
    let shown = asking(
        &fixture,
        &robot,
        &["build", "talker"],
        &[support::Pressed {
            wait_for: None,
            keys: &[],
        }],
    );
    let said = plain(&shown);
    assert_eq!(Some(0), shown.code, "{said:?}");
    assert!(!said.contains("Stop"), "{said:?}");
    assert_eq!(Vec::<String>::new(), changes(&fixture));
}

#[test]
fn without_a_terminal_what_runs_is_left_running_and_said() {
    let fixture = fixture();
    let robot = &fixture.robot;
    fixture.systemd_says(&[
        ("talker.service", "active", "enabled"),
        ("listener.service", "active", "enabled"),
    ]);

    // Nobody can be asked: built as they run, and said.
    let output = fixture.build(robot, &["talker"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(Vec::<String>::new(), changes(&fixture));
    let said = text(&output);
    assert!(
        said.contains(
            "note: talker.service listener.service left running, as there is no terminal to ask in"
        ),
        "{said}"
    );
    assert!(said.contains("Building demo in"), "{said}");

    // Told on the command line instead: stopped first, and started again after
    // the build, which is all `rbm build` does.
    forgotten(&fixture);
    let output = fixture.build(robot, &["talker", "--stop"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        vec![
            "stop -- talker.service listener.service",
            "start -- talker.service listener.service",
        ],
        changes(&fixture)
    );
    let said = text(&output);
    assert!(
        said.contains("Stopping talker.service listener.service"),
        "{said}"
    );
    assert!(
        said.contains("Starting talker.service listener.service: stopped for the build"),
        "{said}"
    );
    assert!(!said.contains("left running"), "{said}");
    assert_eq!(
        ["arg=build", "arg=--packages-select", "arg=demo"],
        fixture.asked()[2..]
    );

    // Only one of them, and nothing said of asking.
    forgotten(&fixture);
    let output = fixture.build(robot, &["talker", "--stop=listener.service"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        vec!["stop -- listener.service", "start -- listener.service"],
        changes(&fixture)
    );

    // A dry run asks the manager nothing: nothing is stopped, and the build is
    // planned as ever.
    forgotten(&fixture);
    let output = fixture.build(robot, &["talker", "--stop", "--dry-run"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(Vec::<String>::new(), fixture.asked_systemd());
    assert_eq!(Vec::<String>::new(), fixture.asked());
    assert!(
        text(&output).contains(&format!(
            "Planned `{} build --packages-select demo` in",
            shown(&fixture.colcon)
        )),
        "{}",
        text(&output)
    );
}

#[test]
fn apply_builds_with_what_runs_stopped_as_told_and_starts_it_again() {
    let fixture = fixture();
    fixture.with_every_script();
    let robot = &fixture.robot;
    fixture.run(robot, &["apply", "--build"], None);
    fixture.systemd_says(&[
        ("talker.service", "active", "enabled"),
        ("listener.service", "active", "enabled"),
        ("logger.service", "active", "enabled"),
    ]);
    forgotten(&fixture);

    // `--stop`: both stopped before the build, and `apply` brings its own up
    // as ever, the other is started again after it.
    let output = fixture.run(robot, &["apply", "--build", "talker", "--stop"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        vec![
            "stop -- talker.service listener.service",
            "enable --now -- talker.service",
            "start -- listener.service",
        ],
        changes(&fixture)
    );
    let said = text(&output);
    assert!(
        said.contains("Starting listener.service: stopped for the build"),
        "{said}"
    );
    assert!(said.contains("Finished 2 started"), "{said}");
    assert!(!said.contains("left running"), "{said}");

    // `--stop=` with one: that one stopped, and the service applied, still
    // running what was built, restarted as ever.
    fixture.systemd_says(&[
        ("talker.service", "active", "enabled"),
        ("listener.service", "active", "enabled"),
    ]);
    forgotten(&fixture);
    let output = fixture.run(
        robot,
        &["apply", "--build", "talker", "--stop=listener"],
        None,
    );
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        vec![
            "stop -- listener.service",
            "restart -- talker.service",
            "start -- listener.service",
        ],
        changes(&fixture)
    );
    assert!(
        text(&output).contains("Restarting talker.service: what it runs was built"),
        "{}",
        text(&output)
    );

    // A service that does not run what is built is refused by name, before
    // anything runs.
    forgotten(&fixture);
    let output = fixture.run(
        robot,
        &["apply", "--build", "talker", "--stop=logger"],
        None,
    );
    assert!(!output.status.success());
    let said = text(&output);
    assert!(
        said.contains("error: `logger` does not run what is about to be built"),
        "{said}"
    );
    assert!(
        said.contains("help: those that do: talker, listener"),
        "{said}"
    );
    assert_eq!(Vec::<String>::new(), changes(&fixture));
    assert_eq!(Vec::<String>::new(), fixture.asked());

    // `--no-stop`: built as they run, nothing said of asking; what still runs
    // is restarted, and nothing is started again.
    forgotten(&fixture);
    let output = fixture.run(robot, &["apply", "--build", "talker", "--no-stop"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(vec!["restart -- talker.service"], changes(&fixture));
    let said = text(&output);
    assert!(!said.contains("left running"), "{said}");
    assert!(!said.contains("stopped for the build"), "{said}");

    // `--force` answers stop all of them, where nobody is asked.
    forgotten(&fixture);
    let output = fixture.run(robot, &["apply", "--build", "talker", "-f"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        vec![
            "stop -- talker.service listener.service",
            "enable --now -- talker.service",
            "start -- listener.service",
        ],
        changes(&fixture)
    );
    assert!(!text(&output).contains("left running"), "{}", text(&output));
}

#[test]
fn restart_with_a_build_stops_its_services_first_without_asking() {
    if support::which("script").is_none() {
        eprintln!("skipped: script is not installed");
        return;
    }
    let fixture = fixture();
    let robot = &fixture.robot;
    let running = [
        ("talker.service", "active", "enabled"),
        ("listener.service", "active", "enabled"),
    ];
    fixture.systemd_says(&running);

    // `restart` stops its own services anyway: stopped first, without a
    // question, built, and started by the restart after it. The other that
    // runs the package is left running, and not asked of.
    let output = fixture.run(robot, &["restart", "--build", "talker"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        vec!["stop -- talker.service", "restart -- talker.service"],
        changes(&fixture)
    );
    let said = text(&output);
    assert!(
        at(&said, "Stopping talker.service") < at(&said, "Building demo in"),
        "{said}"
    );
    assert!(
        at(&said, "Building demo in") < at(&said, "Restarting talker.service"),
        "{said}"
    );
    assert!(!said.contains("left running"), "{said}");

    // The same on a terminal: no question comes, and the command ends.
    fixture.systemd_says(&running);
    forgotten(&fixture);
    let shown = asking(
        &fixture,
        robot,
        &["restart", "--build", "talker"],
        &[support::Pressed {
            wait_for: None,
            keys: &[],
        }],
    );
    let said = plain(&shown);
    assert_eq!(Some(0), shown.code, "{said:?}");
    assert!(!said.contains("Stop them first?"), "{said:?}");
    assert!(!said.contains("Stop it first?"), "{said:?}");
    assert_eq!(
        vec!["stop -- talker.service", "restart -- talker.service"],
        changes(&fixture)
    );

    // `--stop` takes the others in: stopped first, and started again after.
    fixture.systemd_says(&running);
    forgotten(&fixture);
    let output = fixture.run(robot, &["restart", "--build", "talker", "--stop"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        vec![
            "stop -- talker.service listener.service",
            "restart -- talker.service",
            "start -- listener.service",
        ],
        changes(&fixture)
    );

    // `--no-stop` keeps the order as it was: built as they run, then restarted.
    fixture.systemd_says(&running);
    forgotten(&fixture);
    let output = fixture.run(robot, &["restart", "--build", "talker", "--no-stop"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(vec!["restart -- talker.service"], changes(&fixture));

    // A build that failed leaves what it stopped down, as nothing follows.
    fixture.systemd_says(&running);
    forgotten(&fixture);
    let output = fixture.run(robot, &["restart", "--build", "talker"], Some(1));
    assert_eq!(Some(1), output.status.code());
    assert_eq!(vec!["stop -- talker.service"], changes(&fixture));
    assert!(!text(&output).contains("Restarting"), "{}", text(&output));
}

#[test]
fn the_run_as_root_is_given_what_the_build_stopped_and_starts_it_again() {
    let fixture = fixture();
    fixture.with_every_script();
    let robot = &fixture.robot;
    fixture.run(robot, &["apply", "--build"], None);
    // What the build stopped is down, and the rest as it was.
    fixture.systemd_says(&[
        ("talker.service", "inactive", "enabled"),
        ("listener.service", "inactive", "enabled"),
    ]);
    forgotten(&fixture);

    // `apply`: brought up by it, not restarted.
    let output = fixture.run(
        robot,
        &[
            "apply",
            "--build",
            "--built",
            "talker",
            "--stopped",
            "talker.service",
        ],
        None,
    );
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(vec!["enable --now -- talker.service"], changes(&fixture));
    assert!(!text(&output).contains("Restarting"), "{}", text(&output));

    // `install`: nothing started, but what the build stopped.
    forgotten(&fixture);
    let output = fixture.run(
        robot,
        &[
            "install",
            "--build",
            "--built",
            "talker",
            "--stopped",
            "talker.service",
        ],
        None,
    );
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(vec!["start -- talker.service"], changes(&fixture));
    let said = text(&output);
    assert!(
        said.contains("Starting talker.service: stopped for the build"),
        "{said}"
    );
    assert!(
        said.contains(
            "Finished 1 unit file in place already, none started but talker.service, started again after the build"
        ),
        "{said}"
    );

    // `start` and `restart`: what was stopped outside their services is
    // started again, after their own work.
    for verb in ["start", "restart"] {
        fixture.systemd_says(&[
            ("talker.service", "inactive", "enabled"),
            ("listener.service", "inactive", "enabled"),
        ]);
        forgotten(&fixture);
        let output = fixture.run(
            robot,
            &[
                verb,
                "talker",
                "--build",
                "--built",
                "--stopped",
                "listener.service",
            ],
            None,
        );
        assert!(output.status.success(), "{}", text(&output));
        assert_eq!(
            vec![
                format!("{verb} -- talker.service"),
                "start -- listener.service".to_string()
            ],
            changes(&fixture)
        );
        assert!(
            text(&output).contains("Starting listener.service: stopped for the build"),
            "{}",
            text(&output)
        );
    }
}

#[test]
fn what_the_build_stopped_is_started_again_however_its_file_starts_it() {
    let fixture = fixture();
    fixture.with_every_script();
    let robot = &fixture.robot;
    // A service that starts only on demand, and one that is kept running.
    let file = robot.join("rbm.toml");
    std::fs::write(
        &file,
        format!(
            "{}\n[[services]]\nname = \"watchdog\"\ncommand = \"ros2 run demo watch\"\nstart = \"manual\"\n\n\
             [[services]]\nname = \"keeper\"\ncommand = \"ros2 run demo keep\"\nstop = \"manual\"\n",
            std::fs::read_to_string(&file).unwrap()
        ),
    )
    .unwrap();
    fixture.run(robot, &["apply", "--build"], None);
    fixture.systemd_says(&[
        ("talker.service", "active", "enabled"),
        ("listener.service", "active", "enabled"),
        ("bridge.service", "active", "enabled"),
        ("driver.service", "active", "enabled"),
        ("logger.service", "active", "enabled"),
        ("detection.service", "active", "enabled"),
        ("watchdog.service", "active", "enabled"),
        ("keeper.service", "active", "enabled"),
    ]);
    forgotten(&fixture);

    // Stopped with the rest, and started again after the build: the one that
    // starts on demand too, which `apply` would leave down.
    let output = fixture.run(robot, &["apply", "--build", "--stop"], None);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(
        vec![
            "stop -- talker.service listener.service driver.service watchdog.service keeper.service detection.service",
            "enable --now -- talker.service listener.service driver.service keeper.service detection.service",
            "start -- watchdog.service",
        ],
        changes(&fixture)
    );
    let said = text(&output);
    assert!(
        said.contains("Starting watchdog.service: stopped for the build"),
        "{said}"
    );
    assert!(
        said.contains("Enabling talker.service listener.service driver.service keeper.service detection.service for boot, and starting them"),
        "{said}"
    );
    assert!(!said.contains("installed but not started"), "{said}");
    assert!(
        said.contains("Finished 6 started, 2 running already"),
        "{said}"
    );
}
