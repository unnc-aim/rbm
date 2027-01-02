//! `rbm build`: `colcon build` or `catkin build` where the workspaces are,
//! whichever one keeps the workspace: catkin where `.catkin_tools` is, as
//! `catkin config` and `rbm set catkin` leave it, colcon anywhere else.
//!
//! A service names a package, as `ros2 launch PKG …` or `rosrun PKG …` does,
//! and `rbm build SERVICE` builds that one where the service runs, and
//! nothing it depends on: with `--packages-select` for colcon, `--no-deps`
//! for catkin. A directory is built once for every service named in it.
//! Without a service, every workspace of the tree is built whole, this one
//! first and the ones it registers after it.
//!
//! The build runs in the environment of this shell, with the source scripts of
//! the file sourced first, as a unit sources them, except for those inside
//! the workspace: that is what gets built. What follows `--` goes to the
//! build tool as it is, and its exit status is rbm's.
//!
//! `rbm install --build`, `apply --build`, `start --build` and `restart --build`
//! build the same before their own work, as the user who typed the command, and
//! only what needs root runs again as root: a build as root would make root the
//! owner of what it built. A service with nothing to build is left out there and
//! not refused, as the command goes on to it; `apply` and `start` restart what
//! was built where it runs.

use std::ffi::OsString;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cli::args::{Build, Options};
use crate::cli::error::{CliError, CliResult};
use crate::cli::root;
use crate::cli::ros::catkin;
use crate::cli::ros::colcon::{command, sources};
use crate::cli::ros::config::{self, Family, Unit, Workspace};
use crate::cli::ros::deploy::{self, command_line};
use crate::cli::shell::Shell;

use super::{locate, pass_on};

/// What builds a directory: catkin where catkin_tools initialized the
/// workspace, which keeps `.catkin_tools` there, and colcon anywhere else,
/// which keeps nothing of its own to say so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::cli) enum Tool {
    Colcon,
    Catkin,
}

impl Tool {
    pub(in crate::cli) fn of(directory: &Path) -> Tool {
        if catkin::config::is_workspace(directory) {
            Tool::Catkin
        } else {
            Tool::Colcon
        }
    }

    /// The program to run: the one on the `PATH`, or the stand-in that an
    /// environment variable names.
    fn program(self) -> PathBuf {
        let (stand_in, name) = match self {
            Tool::Colcon => ("RBM_COLCON", "colcon"),
            Tool::Catkin => ("RBM_CATKIN", "catkin"),
        };
        std::env::var_os(stand_in)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(name))
    }

    /// What the tool's `build` is given: the packages, named as the tool
    /// takes them and nothing else, then what was passed on.
    fn arguments(self, packages: &[String], passed: &[OsString]) -> Vec<OsString> {
        let mut arguments: Vec<OsString> = vec!["build".into()];
        if !packages.is_empty() {
            // colcon takes the last `--packages-select` it is given, so one
            // of its own would leave out everything the services named.
            let only = match self {
                Tool::Colcon => "--packages-select",
                Tool::Catkin => "--no-deps",
            };
            arguments.push(only.into());
            arguments.extend(packages.iter().map(OsString::from));
        }
        arguments.extend_from_slice(passed);
        arguments
    }

    /// What says that the tool is not on this machine. A container or a Mac
    /// simply has none to run.
    fn missing(self, program: &Path) -> CliError {
        let way_on = match self {
            Tool::Colcon => "install colcon, or source the setup scripts of ROS first",
            Tool::Catkin => "install catkin_tools, or source the setup scripts of ROS first",
        };
        CliError::with_help(
            format!("{} is not on this machine", program.display()),
            way_on.to_string(),
        )
    }
}

/// One build, of one tool, in one directory.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    directory: PathBuf,
    tool: Tool,
    /// The packages to build; every package of the directory when empty.
    packages: Vec<String>,
    /// The source scripts sourced first, in order.
    scripts: Vec<PathBuf>,
}

pub(super) fn run(
    options: &Options,
    shell: &Shell,
    services: &[String],
    passed: &[OsString],
) -> CliResult<()> {
    let family = locate(options, shell)?;
    let targets = plan(&family, services, passed)?;
    for target in &targets {
        target.build(shell, options, passed)?;
    }
    Ok(())
}

/// What `rbm build` does without a service named: every workspace of the
/// `tree`, this one first and the ones it registers after it, built whole.
/// For `rbm add` on a workspace that is not built yet, once the person agrees.
pub(super) fn whole_tree(shell: &Shell, options: &Options, tree: &[Workspace]) -> CliResult<()> {
    for target in whole(tree) {
        target.build(shell, options, &[])?;
    }
    Ok(())
}

/// What building `services` comes to, or the whole tree without them.
/// Everything is settled before anything runs: a service that is not there,
/// or that names no package of its workspace, stops the command first.
fn plan(family: &Family, services: &[String], passed: &[OsString]) -> CliResult<Vec<Target>> {
    if services.is_empty() {
        return Ok(whole(&family.tree));
    }
    let mut targets: Vec<Target> = Vec::new();
    for name in services {
        match add(family, &mut targets, name)? {
            Runs::Package(_) => {}
            Runs::Nothing(unit) => {
                return Err(CliError::with_help(
                    format!("`{}` runs no ROS package: `{}`", unit.name, unit.command),
                    format!(
                        "run `rbm build` in {} for every package there",
                        unit.directory.display()
                    ),
                ));
            }
            Runs::Elsewhere(unit, package) => {
                return Err(CliError::with_help(
                    format!(
                        "{package}, which `{}` runs, is not a package of {}",
                        unit.name,
                        unit.directory.display()
                    ),
                    "it comes from elsewhere, as from the ROS installation; `rbm build` builds every package of the workspace"
                        .to_string(),
                ));
            }
        }
    }
    // colcon takes the last `--packages-select` it is given, so one of its
    // own would leave out everything the services named.
    if targets.iter().any(|target| target.tool == Tool::Colcon)
        && passed.iter().any(|word| word == "--packages-select")
    {
        return Err(CliError::with_help(
            "`--packages-select` after `--` leaves out the services named",
            "name services, or pass `--packages-select` to colcon: not both".to_string(),
        ));
    }
    Ok(targets)
}

/// What a service runs, as far as a build is concerned.
enum Runs {
    /// A package of its workspace: its unit, joined to the build of its directory.
    Package(String),
    /// No ROS package at all.
    Nothing(Unit),
    /// A package that comes from elsewhere.
    Elsewhere(Unit, String),
}

/// Settle the build of one service: the package it runs joins the build of
/// its directory, once however many services run it, and what it runs
/// otherwise is said, for `plan` to refuse or for `--build` to leave out.
fn add(family: &Family, targets: &mut Vec<Target>, name: &str) -> CliResult<Runs> {
    let (workspace, service) = family.find(name)?;
    let unit = workspace.resolve(service);
    let Some(package) = command::package(&unit.command) else {
        return Ok(Runs::Nothing(unit));
    };
    if !sources::packages(&unit.directory).contains(&package) {
        return Ok(Runs::Elsewhere(unit, package));
    }
    let at = targets
        .iter()
        .position(|target| target.directory == unit.directory);
    let target = match at {
        Some(at) => &mut targets[at],
        None => {
            targets.push(Target {
                directory: unit.directory.clone(),
                tool: Tool::of(&unit.directory),
                packages: Vec::new(),
                scripts: outside(&unit.directory, &unit.source_scripts),
            });
            targets.last_mut().expect("just pushed")
        }
    };
    if !target.packages.contains(&package) {
        target.packages.push(package);
    }
    Ok(Runs::Package(unit.unit))
}

/// What `--build` builds before `install`, `apply`, `start` or `restart`.
pub(super) struct Before {
    targets: Vec<Target>,
    /// To restart where they run, as what they run was built: the services
    /// named, or without a name every service of the group `restart` takes
    /// that runs a package of the tree.
    pub rebuilt: Vec<String>,
    /// The services named that run no package of their workspace.
    pub left_out: Vec<String>,
}

/// What `--build` builds for `services`, or for the whole tree without a
/// name: as [`plan`] makes it, with a service that has nothing to build here
/// left out instead of refused, as the command goes on to it. `include_manual`
/// takes in what `start` and `stop` keep out of the group.
pub(super) fn before(
    family: &Family,
    services: &[String],
    include_manual: bool,
) -> CliResult<Before> {
    if services.is_empty() {
        let in_group =
            |unit: &Unit| include_manual || deploy::in_group(unit, deploy::Guard::Restart);
        let rebuilt = deploy::units(&family.tree)
            .into_iter()
            .filter(|unit| in_group(unit) && runs_a_package(unit))
            .map(|unit| unit.unit)
            .collect();
        return Ok(Before {
            targets: whole(&family.tree),
            rebuilt,
            left_out: Vec::new(),
        });
    }
    let mut targets = Vec::new();
    let mut before = Before {
        targets: Vec::new(),
        rebuilt: Vec::new(),
        left_out: Vec::new(),
    };
    for name in services {
        match add(family, &mut targets, name)? {
            Runs::Package(unit) => before.rebuilt.push(unit),
            Runs::Nothing(unit) | Runs::Elsewhere(unit, _) => before.left_out.push(unit.name),
        }
    }
    before.targets = targets;
    Ok(before)
}

/// `--build` before `install`, `apply`, `start` or `restart`: what `rbm build`
/// makes of the services named, or of the whole tree, built now, as this user
/// and before anything needs root, as a build as root would make root the
/// owner of what it builds. A service with nothing to build here is said and
/// left out. The units to restart where they run come back; the run as root
/// that may follow finds them the same way, and builds nothing again. Nothing
/// is built, and nothing comes back, where `--build` was not given.
pub(super) fn first(
    options: &Options,
    shell: &Shell,
    family: &Family,
    requested: &[String],
    build: &Build,
) -> CliResult<Vec<String>> {
    if !build.build {
        return Ok(Vec::new());
    }
    let before = before(family, requested, options.all)?;
    if build.asked() {
        for workspace in &family.tree {
            config::trusted(&workspace.path)?;
        }
        if !before.left_out.is_empty() {
            shell.note(format!(
                "nothing to build for {}",
                before.left_out.join(", ")
            ));
        }
        before.build(shell, options)?;
    }
    Ok(before.rebuilt)
}

/// Whether `unit` runs a package of its own workspace: what a build of the
/// tree builds.
fn runs_a_package(unit: &Unit) -> bool {
    command::package(&unit.command)
        .is_some_and(|package| sources::packages(&unit.directory).contains(&package))
}

impl Before {
    /// Build it all, in the environment of this shell. As root only what is
    /// root's is built: a build would make root the owner of what it builds,
    /// and the user could not build there again.
    pub(super) fn build(&self, shell: &Shell, options: &Options) -> CliResult<()> {
        if root::is_root() {
            for target in &self.targets {
                let owner = std::fs::metadata(&target.directory)
                    .map(|metadata| metadata.uid())
                    .unwrap_or(0);
                if owner != 0 {
                    return Err(CliError::with_help(
                        format!(
                            "`--build` as root would make root the owner of what it builds in {}",
                            target.directory.display()
                        ),
                        "run it without sudo, it asks for the password itself after the build; or run `rbm build` there first"
                            .to_string(),
                    ));
                }
            }
        }
        for target in &self.targets {
            target.build(shell, options, &[])?;
        }
        Ok(())
    }
}

/// Every workspace of the `tree` built whole, with the source scripts from
/// outside each one.
fn whole(tree: &[Workspace]) -> Vec<Target> {
    tree.iter()
        .map(|workspace| Target {
            directory: workspace.directory.clone(),
            tool: Tool::of(&workspace.directory),
            packages: Vec::new(),
            scripts: outside(&workspace.directory, &workspace.source_scripts()),
        })
        .collect()
}

/// The source scripts from outside `directory`: those inside it install what
/// the build is about to make, and are still those of the build before.
fn outside(directory: &Path, scripts: &[PathBuf]) -> Vec<PathBuf> {
    let mut kept = Vec::new();
    for script in scripts {
        if !script.starts_with(directory) && !kept.contains(script) {
            kept.push(script.clone());
        }
    }
    kept
}

/// A line of a shell that sources `scripts`, then runs what it is given.
fn sourced(scripts: &[PathBuf]) -> String {
    let sources: Vec<String> = scripts
        .iter()
        .map(|script| {
            format!(
                ". {}",
                shlex::try_quote(&script.to_string_lossy()).unwrap_or_default()
            )
        })
        .collect();
    format!("{} && exec \"$@\"", sources.join(" && "))
}

impl Target {
    /// Run the build in the directory, on the terminal: what the tool prints
    /// is shown as it comes, and its exit status is passed on.
    fn build(&self, shell: &Shell, options: &Options, passed: &[OsString]) -> CliResult<()> {
        let program = self.tool.program();
        let present: Vec<PathBuf> = self
            .scripts
            .iter()
            .filter(|script| script.is_file())
            .cloned()
            .collect();
        for script in &self.scripts {
            if !script.is_file() {
                shell.warning(format!(
                    "source script not found: {}; building without it",
                    script.display()
                ));
            }
        }
        // Said here rather than by a `command not found` from a shell that
        // sourced the scripts first.
        if root::find(&program.to_string_lossy()).is_none() {
            return Err(self.tool.missing(&program));
        }

        let arguments = self.tool.arguments(&self.packages, passed);
        let shown: Vec<String> = arguments
            .iter()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect();
        let shown: Vec<&str> = shown.iter().map(String::as_str).collect();
        let colcon = command_line(&program, &shown);

        if options.dry_run {
            shell.status(
                "Planned",
                format!("`{colcon}` in {}", self.directory.display()),
            );
            if !present.is_empty() {
                let scripts: Vec<String> = present
                    .iter()
                    .map(|script| script.display().to_string())
                    .collect();
                shell.human(format!("      after sourcing {}", scripts.join(", ")));
            }
            return Ok(());
        }
        let what = if self.packages.is_empty() {
            "every package".to_string()
        } else {
            self.packages.join(", ")
        };
        shell.status(
            "Building",
            format!("{what} in {}", self.directory.display()),
        );

        let mut command = Command::new(&program);
        command.args(&arguments);
        if !present.is_empty() {
            let line = sourced(&present);
            shell.verbose_status(
                "Running",
                format!(
                    "`{} rbm {colcon}`",
                    command_line(Path::new("bash"), &["-c", &line])
                ),
            );
            command = Command::new("bash");
            command
                .args(["-c", &line])
                .arg("rbm")
                .arg(&program)
                .args(&arguments);
        }
        let status =
            command
                .current_dir(&self.directory)
                .status()
                .map_err(|error: std::io::Error| {
                    if error.kind() == std::io::ErrorKind::NotFound {
                        self.tool.missing(&program)
                    } else {
                        CliError::failure(format!("could not run {}: {error}", program.display()))
                    }
                })?;
        pass_on(status.code().unwrap_or(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROS: &str = "/opt/ros/jazzy/setup.bash";

    /// A workspace with seven services: three over the two packages of its
    /// sources, one over a package that is not there, one that runs no package
    /// at all, one kept running and one that starts only on demand.
    fn family() -> (tempfile::TempDir, Family) {
        let temp = tempfile::TempDir::new().unwrap();
        let robot = temp.path().join("robot");
        let package = |directory: &Path, name: &str| {
            std::fs::create_dir_all(directory).unwrap();
            std::fs::write(
                directory.join("package.xml"),
                format!("<package><name>{name}</name></package>"),
            )
            .unwrap();
        };
        package(&robot.join("src/demo_nodes_cpp"), "demo_nodes_cpp");
        package(&robot.join("ws/src/driver"), "driver");
        std::fs::write(
            robot.join("rbm.toml"),
            format!(
                "[default]\nsource_scripts = [\"{ROS}\", \"install/setup.bash\"]\n\
                 [[services]]\nname = \"talker\"\ncommand = \"ros2 launch demo_nodes_cpp talker.launch.xml\"\n\
                 [[services]]\nname = \"listener\"\ncommand = \"ROS_LOG_DIR=logs ros2 run demo_nodes_cpp listener\"\n\
                 [[services]]\nname = \"bridge\"\ncommand = \"ros2 launch foxglove_bridge foxglove_bridge_launch.xml\"\n\
                 [[services]]\nname = \"driver\"\ncommand = \"cd ws && rosrun driver node\"\n\
                 [[services]]\nname = \"logger\"\ncommand = \"python3 log.py\"\n\
                 [[services]]\nname = \"keeper\"\ncommand = \"rosrun driver keep\"\nstop = \"manual\"\n\
                 [[services]]\nname = \"watchdog\"\ncommand = \"ros2 run demo_nodes_cpp listener\"\nstart = \"manual\"\nstop = \"manual\"\n"
            ),
        )
        .unwrap();
        let workspace = Workspace::open(&robot.join("rbm.toml")).unwrap();
        let family = Family::from(workspace).unwrap();
        (temp, family)
    }

    /// What a build comes to, as (directory, tool, packages, scripts).
    type Planned = Vec<(PathBuf, Tool, Vec<String>, Vec<PathBuf>)>;

    fn planned(family: &Family, services: &[&str], passed: &[&str]) -> CliResult<Planned> {
        let passed: Vec<OsString> = passed.iter().map(OsString::from).collect();
        Ok(plan(
            family,
            &services.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            &passed,
        )?
        .into_iter()
        .map(|target| {
            (
                target.directory,
                target.tool,
                target.packages,
                target.scripts,
            )
        })
        .collect())
    }

    #[test]
    fn the_services_named_select_their_packages_once_per_directory() {
        let (temp, family) = family();
        let robot = temp.path().join("robot");
        let ros = PathBuf::from(ROS);

        // Two services on one package: one build, the package named once, and
        // the workspace's own install left out of what is sourced.
        assert_eq!(
            vec![(
                robot.clone(),
                Tool::Colcon,
                vec!["demo_nodes_cpp".to_string()],
                vec![ros.clone()]
            )],
            planned(&family, &["talker", "listener.service"], &[]).unwrap()
        );
        // Every service of the file runs where the file is: a third service,
        // on another package, joins the build there, after what its command
        // does before naming the package.
        assert_eq!(
            vec![(
                robot.clone(),
                Tool::Colcon,
                vec!["demo_nodes_cpp".to_string(), "driver".to_string()],
                vec![ros]
            )],
            planned(&family, &["talker", "driver"], &[]).unwrap()
        );
        // Everything is settled first: a service that names nothing stops it.
        let refused = planned(&family, &["talker", "logger"], &[]).unwrap_err();
        assert!(
            refused
                .message()
                .contains("`logger` runs no ROS package: `python3 log.py`"),
            "{}",
            refused.message()
        );
        assert!(
            refused
                .help_text()
                .unwrap()
                .contains(&robot.display().to_string())
        );
    }

    #[test]
    fn a_package_that_is_not_in_the_workspace_is_refused_by_name() {
        let (_temp, family) = family();
        let refused = planned(&family, &["bridge"], &[]).unwrap_err();
        assert!(
            refused
                .message()
                .contains("foxglove_bridge, which `bridge` runs, is not a package of"),
            "{}",
            refused.message()
        );
    }

    #[test]
    fn a_selection_passed_to_colcon_is_refused_beside_the_services() {
        let (_temp, family) = family();
        let refused = planned(&family, &["talker"], &["--packages-select", "driver"]).unwrap_err();
        assert!(
            refused.message().contains("leaves out the services named"),
            "{}",
            refused.message()
        );
        // Anything else goes to colcon as it is.
        assert_eq!(
            1,
            planned(&family, &["talker"], &["--symlink-install"])
                .unwrap()
                .len()
        );
    }

    #[test]
    fn a_workspace_of_catkin_is_built_with_catkin() {
        let (temp, family) = family();
        let robot = temp.path().join("robot");
        assert_eq!(Tool::Colcon, Tool::of(&robot));

        // The directory catkin keeps is what says so; a file of that name
        // says nothing.
        std::fs::create_dir_all(robot.join(".catkin_tools")).unwrap();
        assert_eq!(Tool::Catkin, Tool::of(&robot));
        std::fs::remove_dir(robot.join(".catkin_tools")).unwrap();
        std::fs::write(robot.join(".catkin_tools"), "").unwrap();
        assert_eq!(Tool::Colcon, Tool::of(&robot));
        std::fs::remove_file(robot.join(".catkin_tools")).unwrap();
        std::fs::create_dir_all(robot.join(".catkin_tools")).unwrap();

        // The packages come after `--no-deps`, which catkin has in place of
        // colcon's `--packages-select`; a selection passed on is no conflict.
        assert_eq!(
            vec![(
                robot.clone(),
                Tool::Catkin,
                vec!["demo_nodes_cpp".to_string()],
                vec![PathBuf::from(ROS)]
            )],
            planned(&family, &["talker"], &[]).unwrap()
        );
        let passed: Vec<OsString> = ["--packages-select", "driver"]
            .iter()
            .map(OsString::from)
            .collect();
        assert_eq!(
            1,
            plan(&family, &["talker".to_string()], &passed)
                .unwrap()
                .len()
        );
        let words = |arguments: Vec<OsString>| -> Vec<String> {
            arguments
                .iter()
                .map(|word| word.to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(
            ["build", "--no-deps", "demo", "--no-status"],
            words(Tool::Catkin.arguments(&["demo".to_string()], &["--no-status".into()]))[..]
        );
        assert_eq!(
            ["build", "--packages-select", "demo"],
            words(Tool::Colcon.arguments(&["demo".to_string()], &[]))[..]
        );
        assert_eq!(["build"], words(Tool::Catkin.arguments(&[], &[]))[..]);
    }

    #[test]
    fn without_a_service_every_workspace_of_the_tree_is_built_whole() {
        let (temp, family) = family();
        let targets = planned(&family, &[], &[]).unwrap();
        assert_eq!(
            vec![(
                temp.path().join("robot"),
                Tool::Colcon,
                Vec::new(),
                vec![PathBuf::from(ROS)]
            )],
            targets
        );
    }

    #[test]
    fn before_names_what_runs_a_package_and_leaves_the_rest_out() {
        let (_temp, family) = family();

        // Named: what runs a package of its workspace is to be restarted, in
        // the order named, whatever `start` and `stop` say; the others are
        // left out, not refused. One build per directory, with every package.
        let named = ["logger", "talker", "bridge", "driver", "keeper"].map(String::from);
        let chosen = before(&family, &named, false).unwrap();
        assert_eq!(
            vec!["talker.service", "driver.service", "keeper.service"],
            chosen.rebuilt
        );
        assert_eq!(vec!["logger", "bridge"], chosen.left_out);
        assert_eq!(1, chosen.targets.len());
        assert_eq!(vec!["demo_nodes_cpp", "driver"], chosen.targets[0].packages);

        // Without a name: every workspace whole, and of it what `rbm restart`
        // takes, a service kept running or started only on demand left alone.
        let whole = before(&family, &[], false).unwrap();
        assert_eq!(
            vec!["talker.service", "listener.service", "driver.service"],
            whole.rebuilt
        );
        assert!(whole.left_out.is_empty());
        assert_eq!(1, whole.targets.len());
        assert!(whole.targets[0].packages.is_empty());

        // Those too with `--all`, as of the group then.
        let all = before(&family, &[], true).unwrap();
        assert_eq!(
            vec![
                "talker.service",
                "listener.service",
                "driver.service",
                "keeper.service",
                "watchdog.service"
            ],
            all.rebuilt
        );
    }
}
