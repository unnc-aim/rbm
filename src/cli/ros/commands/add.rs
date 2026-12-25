//! The `add` wizard: finding what a workspace can run, and writing it into
//! its `rbm.toml`.
//!
//! The packages of the workspace are those that its source scripts bring in,
//! read off the filesystem the way ROS reads them; only what `--show-args`
//! says is asked of ROS itself. With `--external`, what the scripts bring in
//! from outside the workspace follows after them, the packages that came with
//! ROS above all. A source script that is not there, as in a workspace that was
//! never built, is looked past. Offered are the packages with something to
//! run, a launch file or an executable. For each package the person at the
//! terminal says how to run it, with what arguments, and under what name; the
//! result is appended to the file, around whatever comments and services are
//! already there.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use crate::cli::args::Options;
use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::colcon::sources::package_name;
use crate::cli::ros::config::edit::{self, Entry};
use crate::cli::ros::config::{Workspace, is_unit_name};
use crate::cli::ros::inspect::distro::Generation;
use crate::cli::ros::inspect::introspect::{self, Argument, Package};
use crate::cli::ros::terminal::prompt::{self, Prompts};
use crate::cli::shell::Shell;

/// What the workspace can run, and through which source scripts.
pub(in crate::cli) struct Found {
    /// Every package found, those of the workspace first.
    pub packages: Vec<Package>,
    /// The source scripts that are there.
    pub present: Vec<PathBuf>,
    /// Those that are not, by path.
    pub missing: Vec<String>,
}

/// The packages of the workspace, and with `external` what its source scripts
/// bring in from elsewhere, after them. A script that is not there, as in a
/// workspace that was never built, is looked past; only when there is none
/// at all is nothing to be found.
pub(in crate::cli) fn found(workspace: &Workspace, external: bool) -> CliResult<Found> {
    let scripts = workspace.source_scripts();
    let present: Vec<PathBuf> = scripts
        .iter()
        .filter(|script| script.is_file())
        .cloned()
        .collect();
    let missing = introspect::missing(&scripts);
    if !scripts.is_empty() && missing.len() == scripts.len() {
        return Err(CliError::failure(introspect::not_found(&missing)));
    }
    let (own, elsewhere): (Vec<Package>, Vec<Package>) = introspect::packages(&present)
        .map_err(|error| CliError::failure(error.message))?
        .into_iter()
        .partition(|package| package.is_under(&workspace.directory));
    let mut packages = own;
    if external {
        packages.extend(elsewhere);
    }
    Ok(Found {
        packages,
        present,
        missing,
    })
}

impl Found {
    /// The packages that have something to run, a launch file or an
    /// executable: the ones offered, as the wizard could do nothing with the
    /// others.
    pub fn runnable(&self) -> Vec<Package> {
        self.packages
            .iter()
            .filter(|package| runs(&self.present, package))
            .cloned()
            .collect()
    }
}

fn runs(scripts: &[PathBuf], package: &Package) -> bool {
    !package.launch_files().is_empty()
        || introspect::executables(scripts, package).is_ok_and(|names| !names.is_empty())
}

/// How a package is run.
#[derive(Debug, Clone)]
enum Way {
    /// The file as `ros2 launch` names it.
    Launch(String),
    Run(String),
}

/// A service worked out, ready to be written.
struct Planned {
    entry: Entry,
    /// The file has a service of that name already.
    exists: bool,
}

pub fn run(
    target: Option<&str>,
    all_packages: bool,
    external: bool,
    update: bool,
    options: &Options,
    shell: &Shell,
) -> CliResult<()> {
    // The wizard ends in `rbm update`, which is root's business: settled before
    // the first question, since it would have to start over as root. So is a
    // file that only root may write, as the services go into it.
    if update {
        super::require_root(options, shell, "add -u")?;
    }
    let family = super::locate(options, shell)?;
    let workspace = family.own;
    let path = workspace.path.clone();
    super::require_writable(options, shell, &path)?;
    let original = std::fs::read_to_string(&path).map_err(|error| {
        anyhow::Error::new(error).context(format!("could not read {}", path.display()))
    })?;

    shell.status(
        "Discovering",
        format!("the packages of {}", workspace.directory.display()),
    );
    let found = found(&workspace, external)?;
    for script in &found.missing {
        shell.warning(format!(
            "source script not found: {script}; looking into the rest without it"
        ));
    }
    let scripts = &found.present;

    let targets = targets(shell, &workspace, &found, target, all_packages, external)?;
    let mut planned = Vec::new();
    // What to do about a name that is taken: the first answer holds.
    let mut taken: Option<bool> = None;
    for package in &targets {
        let Some(way) = how_to_run(shell, scripts, package)? else {
            continue;
        };
        let (command, default_name, default_description) = match &way {
            Way::Launch(file) => {
                let arguments = match introspect::launch_arguments(scripts, package, file) {
                    Ok(arguments) => arguments,
                    Err(error) => {
                        shell.warning(format!(
                            "could not read the arguments of {file}, skipping {}: {}",
                            package.name, error.message
                        ));
                        continue;
                    }
                };
                let mut tokens = launch_command(package, file);
                for argument in &arguments {
                    let value = prompt::or_cancel(prompt::text(
                        shell,
                        &argument.label(),
                        argument.default.as_deref(),
                        argument.required(),
                    ))?;
                    // One with an empty default is passed when left empty: it
                    // is how a launch file is told to leave something out.
                    if !value.is_empty() || argument.default.as_deref() == Some("") {
                        tokens.push(format!("{}:={value}", argument.name));
                    }
                }
                (
                    join(&tokens),
                    hyphenate(&package.name),
                    package.name.clone(),
                )
            }
            Way::Run(executable) => {
                let mut tokens = match package.generation {
                    // ROS 1 takes no parameters on the command line of a node.
                    Generation::Ros1 => vec![
                        "rosrun".to_string(),
                        package.name.clone(),
                        executable.clone(),
                    ],
                    Generation::Ros2 => vec![
                        "ros2".to_string(),
                        "run".to_string(),
                        package.name.clone(),
                        executable.clone(),
                    ],
                };
                if package.generation == Generation::Ros2 {
                    let parameters = parameters(shell)?;
                    let config = config_file(shell, package)?;
                    if !parameters.is_empty() || config.is_some() {
                        tokens.push("--ros-args".to_string());
                        for parameter in &parameters {
                            tokens.push("-p".to_string());
                            tokens.push(parameter.clone());
                        }
                        if let Some(config) = config {
                            tokens.push("--params-file".to_string());
                            tokens.push(config);
                        }
                    }
                }
                (
                    join(&tokens),
                    hyphenate(&format!("{}-{executable}", package.name)),
                    format!("{} ({executable})", package.name),
                )
            }
        };
        let name = unit_name(shell, &default_name)?;
        let description = prompt::or_cancel(prompt::text(
            shell,
            "description",
            Some(&default_description),
            false,
        ))?;

        let exists = workspace
            .services()
            .iter()
            .any(|service| same_unit(&service.name, &name));
        let replace = if exists {
            match taken {
                Some(replace) => replace,
                None => {
                    let answer = prompt::or_cancel(prompt::select(
                        shell,
                        &format!("'{name}' is in the file already. What now?"),
                        &[
                            "Overwrite it",
                            "Overwrite, and the ones that follow",
                            "Skip it",
                            "Skip it, and the ones that follow",
                        ],
                        0,
                    ))?;
                    match answer {
                        0 => true,
                        1 => {
                            taken = Some(true);
                            true
                        }
                        2 => false,
                        _ => {
                            taken = Some(false);
                            false
                        }
                    }
                }
            }
        } else {
            false
        };
        if exists && !replace {
            shell.note(format!("skipping {name}, which is in the file already"));
            continue;
        }
        planned.push(Planned {
            entry: Entry {
                name,
                command,
                description: (!description.is_empty()).then_some(description),
                source_scripts: own_scripts(&workspace, &found, package),
            },
            exists,
        });
    }

    if planned.is_empty() {
        shell.note("nothing to add");
        return Ok(());
    }
    shell.human("Services to write:");
    for service in &planned {
        let replaces = if service.exists {
            ", replacing what the file has"
        } else {
            ""
        };
        shell.human(format!("  {}{replaces}", service.entry.name));
        shell.human(format!("      {}", service.entry.command));
        if let Some(scripts) = &service.entry.source_scripts {
            let quoted: Vec<String> = scripts
                .iter()
                .map(|script| format!("\"{script}\""))
                .collect();
            shell.human(format!("      source_scripts = [{}]", quoted.join(", ")));
        }
    }
    if !Prompts::new(shell, false, false).yes_no("Write them to the config?", true)? {
        shell.note("nothing was written");
        return Ok(());
    }
    if std::fs::read_to_string(&path).is_ok_and(|now| now != original) {
        return Err(CliError::failure(format!(
            "{} changed while the wizard was open; run `rbm add` again",
            path.display()
        )));
    }
    let entries: Vec<(Entry, bool)> = planned
        .iter()
        .map(|service| (service.entry.clone(), service.exists))
        .collect();
    edit::write_services(&path, &entries).map_err(|error| CliError::failure(error.to_string()))?;
    shell.status(
        "Finished",
        format!("wrote {} service(s) to {}", planned.len(), path.display()),
    );
    if update {
        return super::units::update(options, shell, &[]);
    }
    shell.note("`sudo rbm update` brings the services online");
    Ok(())
}

/// The packages to add: the one named, every one, or the ones picked.
fn targets(
    shell: &Shell,
    workspace: &Workspace,
    found: &Found,
    target: Option<&str>,
    all_packages: bool,
    external: bool,
) -> CliResult<Vec<Package>> {
    let packages = found.runnable();
    if let Some(target) = target {
        let path = expand(target);
        if target.contains('/') || path.exists() {
            return Ok(vec![package_at(workspace, found, &path)?]);
        }
        return match packages.iter().find(|package| package.name == target) {
            Some(package) => Ok(vec![package.clone()]),
            // Found, but with nothing that could be run.
            None if found.packages.iter().any(|package| package.name == target) => {
                Err(CliError::failure(format!(
                    "package '{target}' has no launch file or executable to run"
                )))
            }
            None => Err(CliError::with_help(
                format!("package '{target}' is not installed in this workspace"),
                if external {
                    "build the workspace first (`colcon build`)".to_string()
                } else {
                    "for a package from outside the workspace, rerun with `--external`".to_string()
                },
            )),
        };
    }
    if all_packages {
        return Ok(packages.to_vec());
    }
    if packages.is_empty() {
        if found.packages.is_empty() {
            if external {
                shell.note("no package was found through the source scripts of this file");
            } else {
                shell.note("no package of this workspace is installed; build it first (`colcon build`), or pass `--external` for the packages from outside the workspace");
            }
        } else {
            shell.note("no package has a launch file or an executable to run");
        }
        return Ok(Vec::new());
    }
    let names: Vec<&str> = packages
        .iter()
        .map(|package| package.name.as_str())
        .collect();
    Ok(
        prompt::or_cancel(prompt::select_many(shell, "Packages to add", &names))?
            .into_iter()
            .filter_map(|index| packages.get(index).cloned())
            .collect(),
    )
}

/// The source scripts a service is written with of its own, or `None` to leave
/// it to `[default]`.
fn own_scripts(workspace: &Workspace, found: &Found, package: &Package) -> Option<Vec<String>> {
    // With a script of the file missing, as in a workspace that was never
    // built, the service gets the ones that are there: the package was found
    // through them, and at deploy time it would be skipped over the one that
    // is not.
    if !found.missing.is_empty() {
        return Some(spelled(&found.present));
    }
    // A package from outside the workspace needs nothing of it, and should not
    // depend on its being built: it gets the scripts from outside the
    // workspace, as the example configuration does.
    if package.is_under(&workspace.directory) {
        return None;
    }
    let outside: Vec<PathBuf> = found
        .present
        .iter()
        .filter(|script| !script.starts_with(&workspace.directory))
        .cloned()
        .collect();
    (!outside.is_empty()).then(|| spelled(&outside))
}

fn spelled(scripts: &[PathBuf]) -> Vec<String> {
    scripts
        .iter()
        .map(|script| script.display().to_string())
        .collect()
}

/// The package a path of the workspace belongs to: the nearest `package.xml`
/// above it names it, among the packages that have something to run.
fn package_at(workspace: &Workspace, found: &Found, path: &Path) -> CliResult<Package> {
    if !path.exists() {
        return Err(CliError::failure(format!(
            "path does not exist: {}",
            path.display()
        )));
    }
    let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let path = real(path);
    if !path.starts_with(real(&workspace.directory)) {
        return Err(CliError::failure(format!(
            "'{}' is not inside this workspace",
            path.display()
        )));
    }
    let offered = found.runnable();
    let mut directory = Some(path.as_path());
    while let Some(current) = directory {
        if let Ok(text) = std::fs::read_to_string(current.join("package.xml"))
            && let Some(name) = package_name(&text)
        {
            if let Some(package) = offered.iter().find(|package| package.name == name) {
                return Ok(package.clone());
            }
            // Installed, but with nothing that could be run.
            if found.packages.iter().any(|package| package.name == name) {
                return Err(CliError::failure(format!(
                    "package '{name}' has no launch file or executable to run"
                )));
            }
        }
        directory = current.parent();
    }
    Err(CliError::failure(format!(
        "could not find the package of '{}': it is not installed in this workspace",
        path.display()
    )))
}

/// `~/` as the home directory.
fn expand(target: &str) -> PathBuf {
    if let Some(rest) = target.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return Path::new(&home).join(rest);
    }
    PathBuf::from(target)
}

/// What the person at the terminal says about a package, or `None` to skip.
fn how_to_run(shell: &Shell, scripts: &[PathBuf], package: &Package) -> CliResult<Option<Way>> {
    let launch = package.launch_files();
    let executables = match introspect::executables(scripts, package) {
        Ok(executables) => executables,
        Err(error) => {
            shell.warning(format!(
                "could not list the executables of {}: {}",
                package.name, error.message
            ));
            Vec::new()
        }
    };
    let mut choices = Vec::new();
    let mut ways = Vec::new();
    for file in &launch {
        let name = package.launch_name(file, &launch);
        choices.push(format!("launch: {name}"));
        ways.push(Way::Launch(name));
    }
    for executable in &executables {
        choices.push(format!("run: {executable}"));
        ways.push(Way::Run(executable.clone()));
    }
    if choices.is_empty() {
        shell.warning(format!(
            "package {} has no launch files or executables; skipping it",
            package.name
        ));
        return Ok(None);
    }
    let choices: Vec<&str> = choices.iter().map(String::as_str).collect();
    let index = prompt::or_cancel(prompt::select(
        shell,
        &format!("[{}] choose how to run it", package.name),
        &choices,
        0,
    ))?;
    Ok(Some(ways[index].clone()))
}

/// The command line that runs a launch file: by package and name, or by
/// path alone where ROS 1 only knows it so.
fn launch_command(package: &Package, file: &str) -> Vec<String> {
    match (package.generation, file.contains('/')) {
        (Generation::Ros1, true) => vec!["roslaunch".to_string(), file.to_string()],
        (Generation::Ros1, false) => vec![
            "roslaunch".to_string(),
            package.name.clone(),
            file.to_string(),
        ],
        (Generation::Ros2, true) => {
            vec!["ros2".to_string(), "launch".to_string(), file.to_string()]
        }
        (Generation::Ros2, false) => vec![
            "ros2".to_string(),
            "launch".to_string(),
            package.name.clone(),
            file.to_string(),
        ],
    }
}

/// Parameters typed as `key:=value`, until an empty line.
fn parameters(shell: &Shell) -> CliResult<Vec<String>> {
    shell.human("Parameters as key:=value, one per line; an empty line ends them.");
    let mut parameters = Vec::new();
    loop {
        let typed = prompt::or_cancel(prompt::text(shell, "param", None, false))?;
        if typed.is_empty() {
            return Ok(parameters);
        }
        if typed.contains(":=") {
            parameters.push(typed);
        } else {
            shell.warning("expected key:=value; the line was left out".to_string());
        }
    }
}

/// A parameter file of the package, when one is wanted.
fn config_file(shell: &Shell, package: &Package) -> CliResult<Option<String>> {
    let files = package.config_files();
    if files.is_empty() {
        return Ok(None);
    }
    let mut choices = vec!["none".to_string()];
    choices.extend(files.iter().map(|file| {
        file.file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
    }));
    let choices: Vec<&str> = choices.iter().map(String::as_str).collect();
    Ok(
        match prompt::or_cancel(prompt::select(
            shell,
            &format!("[{}] a parameter file for it?", package.name),
            &choices,
            0,
        ))? {
            index if index > 0 => Some(files[index - 1].to_string_lossy().into_owned()),
            _ => None,
        },
    )
}

/// The name of the unit, until it can be one.
fn unit_name(shell: &Shell, default: &str) -> CliResult<String> {
    for _ in 0..5 {
        let name = prompt::or_cancel(prompt::text(shell, "unit_name", Some(default), false))?;
        if is_unit_name(&name) {
            return Ok(name);
        }
        shell.warning(
            "enter a unit name: letters, digits, ., _, @ and -, not starting with a symbol"
                .to_string(),
        );
    }
    Ok(default.to_string())
}

/// A package name as a unit is named, with hyphens where it has underscores.
fn hyphenate(name: &str) -> String {
    name.replace('_', "-")
}

/// Whether two names are the same unit, with or without the suffix.
fn same_unit(first: &str, second: &str) -> bool {
    crate::cli::ros::config::unit_file_name(first)
        == crate::cli::ros::config::unit_file_name(second)
}

/// A command line as it could be typed: a word is quoted only where a shell
/// would read something into it, so that `name:=value` stays as it is.
fn join(tokens: &[String]) -> String {
    tokens
        .iter()
        .map(|token| {
            let plain = !token.is_empty()
                && token.chars().all(|character| {
                    !character.is_control() && !"|\"'`$;&<>()*?[]{}#~%! 	".contains(character)
                });
            if plain {
                token.clone()
            } else {
                shlex::try_quote(token)
                    .unwrap_or(Cow::Borrowed(token.as_str()))
                    .into_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl Argument {
    /// How an argument is asked for by name.
    fn label(&self) -> String {
        match (&self.description, &self.default) {
            (description, _) if !description.is_empty() => {
                format!("{}  ({description})", self.name)
            }
            _ => self.name.clone(),
        }
    }

    /// Whether it has to be given: there is no default for it.
    fn required(&self) -> bool {
        self.default.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_is_named_by_its_package_xml() {
        assert_eq!(
            Some("chassis_controller".to_string()),
            package_name(
                "<?xml version=\"1.0\"?>\n<package format=\"3\">\n  <name>\n    chassis_controller\n  </name>\n</package>\n"
            )
        );
        assert_eq!(
            None,
            package_name("<package format=\"3\"><version>1.0</version></package>")
        );
    }

    #[test]
    fn names_are_hyphenated_and_commands_quoted() {
        assert_eq!("foxglove-bridge", hyphenate("foxglove_bridge"));
        assert_eq!("demo-talker", hyphenate("demo-talker"));
        assert_eq!(
            "ros2 launch vision vision.launch.py robot_name:=anymal_c 'period:=\"a b\"'",
            join(
                &[
                    "ros2",
                    "launch",
                    "vision",
                    "vision.launch.py",
                    "robot_name:=anymal_c",
                    "period:=\"a b\"",
                ]
                .map(str::to_string),
            )
        );
        assert_eq!("''", join(&["".to_string()]));
        assert!(same_unit("bringup", "bringup.service"));
        assert!(!same_unit("bringup", "bring"));
    }

    #[test]
    fn a_service_gets_source_scripts_of_its_own_only_where_it_needs_one() {
        let temp = tempfile::TempDir::new().unwrap();
        let path = temp.path().join("ws/rbm.toml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            "[default]\nsource_scripts = [\"/opt/ros/jazzy/setup.bash\", \"install/setup.bash\"]\n",
        )
        .unwrap();
        let workspace = Workspace::open(&path).unwrap();
        let jazzy = PathBuf::from("/opt/ros/jazzy/setup.bash");
        let own_script = workspace.directory.join("install/setup.bash");
        let package = |under: bool| Package {
            name: "demo".to_string(),
            share: if under {
                workspace.directory.join("install/demo/share/demo")
            } else {
                PathBuf::from("/opt/ros/jazzy/share/demo")
            },
            generation: Generation::Ros2,
        };
        let found = |present: Vec<PathBuf>, missing: Vec<String>| Found {
            packages: Vec::new(),
            present,
            missing,
        };

        let of_ros = spelled(std::slice::from_ref(&jazzy));

        // Built: a package of the workspace leaves it to [default]; one that
        // came with ROS takes the scripts from outside the workspace, and
        // does not depend on the workspace.
        let built = found(vec![jazzy.clone(), own_script.clone()], Vec::new());
        assert_eq!(None, own_scripts(&workspace, &built, &package(true)));
        assert_eq!(
            Some(of_ros.clone()),
            own_scripts(&workspace, &built, &package(false))
        );

        // Never built: the service gets the scripts that are there, since it
        // would be skipped at deploy time over the one that is not.
        let never_built = found(vec![jazzy.clone()], vec![own_script.display().to_string()]);
        for under in [true, false] {
            assert_eq!(
                Some(of_ros.clone()),
                own_scripts(&workspace, &never_built, &package(under))
            );
        }

        // Nothing from outside to give: [default] it is.
        let inside = found(vec![own_script], Vec::new());
        assert_eq!(None, own_scripts(&workspace, &inside, &package(false)));
    }

    #[test]
    fn an_argument_is_asked_for_by_name_with_what_it_is_about() {
        let argument = Argument {
            name: "robot_name".to_string(),
            default: Some("anymal_c".to_string()),
            description: "the name of the robot".to_string(),
        };
        assert_eq!("robot_name  (the name of the robot)", argument.label());
        assert!(!argument.required());
        let argument = Argument {
            name: "period".to_string(),
            default: None,
            description: String::new(),
        };
        assert_eq!("period", argument.label());
        assert!(argument.required());
    }
}
