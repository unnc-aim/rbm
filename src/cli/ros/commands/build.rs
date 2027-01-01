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

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cli::args::Options;
use crate::cli::error::{CliError, CliResult};
use crate::cli::root;
use crate::cli::ros::catkin;
use crate::cli::ros::colcon::{command, sources};
use crate::cli::ros::config::{Family, Workspace};
use crate::cli::ros::deploy::command_line;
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
        let (workspace, service) = family.find(name)?;
        let unit = workspace.resolve(service);
        let Some(package) = command::package(&unit.command) else {
            return Err(CliError::with_help(
                format!("`{}` runs no ROS package: `{}`", unit.name, unit.command),
                format!(
                    "run `rbm build` in {} for every package there",
                    unit.directory.display()
                ),
            ));
        };
        if !sources::packages(&unit.directory).contains(&package) {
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

    /// A workspace with five services: three over the two packages of its
    /// sources, one over a package that is not there, and one that runs no
    /// package at all.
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
                 [[services]]\nname = \"logger\"\ncommand = \"python3 log.py\"\n"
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
}
