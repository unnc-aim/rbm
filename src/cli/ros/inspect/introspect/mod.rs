//! Looking into a ROS workspace through its own command line.
//!
//! Every command runs in a shell that first sources the setup scripts of the
//! workspace, so the caller only passes their absolute paths. ROS 1 and ROS 2
//! answer differently, so each has a reader of its own. The parsers are pure,
//! so they are tested without ROS; the outputs they read were captured from
//! ROS 2 Jazzy and ROS 1 Noetic.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::distro::Generation;

/// Why a workspace could not be looked into, in so many words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LookError {
    pub message: String,
}

type Result<T> = std::result::Result<T, LookError>;

/// What `ros2 launch` takes as a launch file, without the dot.
const LAUNCH_EXTENSIONS: [&str; 4] = ["py", "xml", "yaml", "yml"];
/// What `roslaunch` takes.
const ROS1_LAUNCH_EXTENSIONS: [&str; 1] = ["launch"];

/// A package of the workspace, and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    /// The directory of its `launch` and `config`: the package itself for
    /// ROS 1, `share/<name>` under its prefix for ROS 2.
    pub share: PathBuf,
    pub generation: Generation,
}

impl Package {
    /// Whether the package was installed under `directory`: it is the
    /// workspace's own, not one of the ROS installation.
    pub fn is_under(&self, directory: &Path) -> bool {
        // As ROS names it, or as the filesystem resolves the two.
        self.share.starts_with(directory) || {
            let real =
                |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
            real(&self.share).starts_with(real(directory))
        }
    }

    /// Where the package was installed: the prefix it is under for ROS 2, the
    /// directory above the package for ROS 1.
    pub fn prefix(&self) -> &Path {
        let above = self.share.parent();
        match self.generation {
            Generation::Ros2 => above.and_then(Path::parent).unwrap_or(&self.share),
            Generation::Ros1 => above.unwrap_or(&self.share),
        }
    }

    /// The launch files of the package, anywhere below its `launch` directory.
    pub fn launch_files(&self) -> Vec<PathBuf> {
        let extensions: &[&str] = match self.generation {
            Generation::Ros1 => &ROS1_LAUNCH_EXTENSIONS,
            Generation::Ros2 => &LAUNCH_EXTENSIONS,
        };
        walk(&self.share.join("launch"))
            .into_iter()
            .filter(|path| {
                path.extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| extensions.contains(&extension))
            })
            .collect()
    }

    /// The parameter files of the package, in its `config` directory.
    pub fn config_files(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(self.share.join("config"))
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| path.is_file())
                    .collect()
            })
            .unwrap_or_default();
        files.sort();
        files
    }

    /// What a launch file is named by: its name when no other of the package
    /// has the same, its path otherwise. ROS 1 only knows a file at the top
    /// of `launch` by its name, and takes the path of anything below.
    pub fn launch_name(&self, file: &Path, all: &[PathBuf]) -> String {
        let name = file
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let unique = all
            .iter()
            .filter(|other| other.file_name() == Path::new(&name).file_name())
            .count()
            == 1;
        let at_the_top = file.parent() == Some(self.share.join("launch").as_path());
        if unique && (at_the_top || self.generation == Generation::Ros2) {
            name
        } else {
            file.to_string_lossy().into_owned()
        }
    }
}

/// Every file below `directory`, by path; nothing when there is none.
fn walk(directory: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files.extend(walk(&path));
        } else if path.is_file() {
            files.push(path);
        }
    }
    files.sort();
    files
}

/// A launch argument as the command line of a release lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Argument {
    pub name: String,
    /// `None` when the argument has to be given.
    pub default: Option<String>,
    pub description: String,
}

/// Whether every setup script is there, as a service needs them to be.
fn check(setup: &[PathBuf]) -> Result<()> {
    let missing = missing(setup);
    if missing.is_empty() {
        return Ok(());
    }
    Err(LookError {
        message: not_found(&missing),
    })
}

/// The setup scripts that are not there, by path.
pub fn missing(setup: &[PathBuf]) -> Vec<String> {
    setup
        .iter()
        .filter(|script| !script.is_file())
        .map(|script| script.display().to_string())
        .collect()
}

/// What says that setup scripts are not there.
pub fn not_found(missing: &[String]) -> String {
    format!(
        "workspace setup script not found: {}. Is the workspace built? (run `colcon build`)",
        missing.join(", ")
    )
}

/// Run a command in a shell that sourced `setup` first, and return what it
/// printed.
pub fn run(setup: &[PathBuf], arguments: &[&str]) -> Result<String> {
    check(setup)?;
    let sources: String = setup
        .iter()
        .map(|script| {
            format!(
                ". {} && ",
                shlex::try_quote(&script.to_string_lossy()).unwrap_or_default()
            )
        })
        .collect();
    let mut command = Command::new("bash");
    command
        .arg("-c")
        .arg(format!("{sources}exec \"$@\""))
        .arg("rbm")
        .args(arguments);
    // What a service gets: nothing of the terminal's environment, only what
    // the setup scripts bring in.
    command.env_clear();
    for variable in ["PATH", "HOME", "USER", "LOGNAME", "LANG", "LC_ALL"] {
        if let Some(value) = std::env::var_os(variable) {
            command.env(variable, value);
        }
    }
    let output = command.output().map_err(|error| LookError {
        message: format!("could not run bash to source the workspace: {error}"),
    })?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    if arguments
        .first()
        .is_some_and(|program| *program != "printenv")
        && output.status.code() == Some(127)
    {
        return Err(LookError {
            message: format!(
                "`{}` was not found after sourcing the workspace setup. Is ROS installed and the workspace built?",
                arguments[0]
            ),
        });
    }
    let text = |bytes: &[u8]| plain(&String::from_utf8_lossy(bytes)).trim().to_string();
    let mut message = text(&output.stderr);
    if message.is_empty() {
        message = text(&output.stdout);
    }
    if message.is_empty() && arguments == ["printenv", "AMENT_PREFIX_PATH"] {
        message =
            "No ament package index is available. Source ROS 2 or build the workspace.".to_string();
    }
    if message.starts_with("Traceback") {
        message = message.lines().last().unwrap_or_default().to_string();
    }
    Err(LookError {
        message: format!(
            "`{}` failed (exit {}): {}",
            arguments.join(" "),
            output.status.code().unwrap_or_default(),
            message.chars().take(400).collect::<String>()
        ),
    })
}

/// What a program printed, without the colors it put in: ROS 1 colors its
/// errors whether or not a terminal is there to show them.
fn plain(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        if character != '\x1b' {
            plain.push(character);
            continue;
        }
        // A color: escape, `[`, then up to the letter that ends it.
        if characters.peek() == Some(&'[') {
            for character in characters.by_ref() {
                if character.is_ascii_alphabetic() {
                    break;
                }
            }
        }
    }
    plain
}

/// Which generation the setup scripts bring in. ROS says it in `ROS_VERSION`;
/// where that is too old to exist, what it sets says instead.
pub fn generation(setup: &[PathBuf]) -> Result<Generation> {
    check(setup)?;
    if let Ok(version) = run(setup, &["printenv", "ROS_VERSION"]) {
        match version.trim() {
            "1" => return Ok(Generation::Ros1),
            "2" => return Ok(Generation::Ros2),
            _ => {}
        }
    }
    let says = |variable: &str| run(setup, &["printenv", variable]).is_ok();
    if says("AMENT_PREFIX_PATH") || !says("ROS_PACKAGE_PATH") {
        Ok(Generation::Ros2)
    } else {
        Ok(Generation::Ros1)
    }
}

/// Every package of the workspace's index, by name. The first prefix that has
/// a package wins, as it does for ROS: an overlay comes before what it covers.
pub fn packages(setup: &[PathBuf]) -> Result<Vec<Package>> {
    let generation = generation(setup)?;
    let mut packages = match generation {
        // `rospack` names each package by its directory, built or not.
        Generation::Ros1 => parse_rospack(&run(setup, &["rospack", "list"])?)
            .into_iter()
            .map(|(name, share)| Package {
                name,
                share,
                generation,
            })
            .collect::<Vec<_>>(),
        Generation::Ros2 => {
            let paths = run(setup, &["printenv", "AMENT_PREFIX_PATH"])?;
            let mut packages: Vec<Package> = Vec::new();
            // `printenv` ends its line after the last prefix, which is the
            // one of the ROS installation when a workspace is sourced over it.
            for prefix in paths.trim().split(':').filter(|prefix| !prefix.is_empty()) {
                let index = Path::new(prefix).join("share/ament_index/resource_index/packages");
                let Ok(entries) = std::fs::read_dir(&index) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    // A package is only taken once, from the first prefix that has it.
                    if !name.starts_with('.')
                        && entry.path().is_file()
                        && !packages.iter().any(|package| package.name == name)
                    {
                        packages.push(Package {
                            share: Path::new(prefix).join("share").join(&name),
                            name,
                            generation,
                        });
                    }
                }
            }
            packages
        }
    };
    packages.sort_by(|first, second| first.name.cmp(&second.name));
    Ok(packages)
}

/// Read `rospack list`, whose lines are `<name> <directory>`.
pub fn parse_rospack(output: &str) -> Vec<(String, PathBuf)> {
    output
        .lines()
        .filter_map(|line| {
            let (name, directory) = line.trim().split_once(char::is_whitespace)?;
            (!name.is_empty() && !directory.is_empty())
                .then(|| (name.to_string(), PathBuf::from(directory.trim_start())))
        })
        .collect()
}

/// The executables of a package, as `rosrun` finds them.
pub fn executables(setup: &[PathBuf], package: &Package) -> Result<Vec<String>> {
    if package.generation == Generation::Ros2 {
        return Ok(parse_executables(&run(
            setup,
            &["ros2", "pkg", "executables", &package.name],
        )?));
    }
    // ROS 1: where catkin puts them, `lib/<name>` under every prefix on the
    // path, and then anywhere in the package itself.
    let mut directories: Vec<PathBuf> = run(setup, &["printenv", "CMAKE_PREFIX_PATH"])
        .unwrap_or_default()
        .trim()
        .split(':')
        .filter(|prefix| !prefix.is_empty())
        .map(|prefix| Path::new(prefix).join("lib").join(&package.name))
        .filter(|directory| directory.is_dir())
        .collect();
    directories.push(package.share.clone());
    let mut names = Vec::new();
    for path in directories
        .into_iter()
        .flat_map(|directory| walk(&directory))
    {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        // An executable by its permission bits, as `rosrun` looks for it.
        let runnable = std::fs::metadata(&path)
            .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false);
        if runnable && !names.iter().any(|known: &String| known == name) {
            names.push(name.to_string());
        }
    }
    Ok(names)
}

/// The arguments of a launch file, as the command line of the release lists
/// them. `file` is what names it: its name, or its path when another has the
/// same.
pub fn launch_arguments(setup: &[PathBuf], package: &Package, file: &str) -> Result<Vec<Argument>> {
    if package.generation == Generation::Ros2 {
        return Ok(parse_show_args(&run(
            setup,
            &["ros2", "launch", &package.name, file, "--show-args"],
        )?));
    }
    let named = if file.contains('/') {
        vec!["roslaunch", "--ros-args", file]
    } else {
        vec!["roslaunch", "--ros-args", &package.name, file]
    };
    Ok(parse_ros_args(&run(setup, &named)?))
}

/// Read `ros2 pkg executables`, whose lines are `<package> <executable>`.
/// Returns the executables, in order and once each.
pub fn parse_executables(output: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        let words: Vec<&str> = line.split_whitespace().collect();
        // The last word is the executable; the first the package, when there is one.
        let name = if words.len() >= 2 {
            words[words.len() - 1]
        } else {
            words[0]
        };
        if !names.iter().any(|known| known == name) {
            names.push(name.to_string());
        }
    }
    names
}

/// Read `ros2 launch --show-args`. The layout differs between ROS 2 releases,
/// so only the shape is relied on: a `'name':` line, then its description and
/// its default in some spelling.
pub fn parse_show_args(output: &str) -> Vec<Argument> {
    let mut arguments: Vec<Argument> = Vec::new();
    for line in output.lines() {
        match header(line) {
            Some((name, rest)) => arguments.push(Argument {
                name: name.to_string(),
                default: None,
                description: rest.trim().to_string(),
            }),
            None => {
                if let Some(last) = arguments.last_mut() {
                    let line = line.trim();
                    if !last.description.is_empty() && !line.is_empty() {
                        last.description.push(' ');
                    }
                    last.description.push_str(line);
                }
            }
        }
    }
    for argument in &mut arguments {
        split_default(argument);
        if argument.description == "no description given" {
            argument.description.clear();
        }
    }
    arguments
        .into_iter()
        .filter(|argument| !argument.name.is_empty())
        .collect()
}

/// The line that starts an argument: `'name':`, possibly with text after it.
fn header(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_start();
    let line = line.strip_prefix('\'')?;
    let end = line.find('\'')?;
    let name = &line[..end];
    let rest = line[end + 1..].trim_start();
    let rest = rest.strip_prefix(':')?;
    Some((name, rest))
}

/// Take the default out of an argument's text, in any of its spellings:
/// `(default: 'x')`, `default value: 'x'`, `default='x'` or `Default: x`.
fn split_default(argument: &mut Argument) {
    let text = argument.description.trim();
    let lower = text.to_lowercase();
    let marks = ["(default:", "default value:", "default=", "default:"];
    let Some(mut position) = marks.iter().filter_map(|mark| lower.rfind(mark)).max() else {
        return;
    };
    // `(default: ...)` is one phrase; its opening bracket belongs to the default.
    if position > 0 && text[..position].ends_with('(') {
        position -= 1;
    }
    let value = text[position..]
        .split_once([':', '='])
        .map_or("", |(_, value)| value)
        .trim();
    let value = value.trim_end_matches(')').trim();
    let value = value
        .strip_prefix('\'')
        .and_then(|value| value.strip_suffix('\''))
        .or_else(|| {
            value
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
        })
        .unwrap_or(value);
    argument.default = Some(value.to_string());
    argument.description = text[..position]
        .trim_end()
        .trim_end_matches(',')
        .trim()
        .to_string();
}

/// Read `roslaunch --ros-args`. The arguments that have to be given are
/// listed apart, and each of the others shows its default. One set to a
/// constant is no argument, and is left out by ROS itself.
pub fn parse_ros_args(output: &str) -> Vec<Argument> {
    let mut arguments: Vec<Argument> = Vec::new();
    let mut required = false;
    for line in output.lines().map(str::trim) {
        match line {
            "Required Arguments:" => required = true,
            "Optional Arguments:" => required = false,
            "" | "No arguments." => {}
            _ => arguments.push(argument_of(line, required)),
        }
    }
    arguments
}

/// One line of `roslaunch --ros-args`: `name: description`, or with
/// ` (default "x")` before the colon when there is one.
fn argument_of(line: &str, required: bool) -> Argument {
    let set = (!required)
        .then(|| line.find(" (default \""))
        .flatten()
        .map(|open| {
            // The default runs to the quote that closes the bracket; the
            // description follows after the colon, when there is one.
            let close = line[open..].find("\")").map_or(line.len(), |at| open + at);
            (
                &line[..open],
                line[open + " (default \"".len()..close].to_string(),
                line[close + "\")".len()..].strip_prefix(": ").unwrap_or(""),
            )
        });
    match set {
        Some((name, value, description)) => Argument {
            name: name.to_string(),
            default: Some(value),
            description: description.trim().to_string(),
        },
        None => {
            let (name, description) = line.split_once(": ").unwrap_or((line, ""));
            Argument {
                name: name.to_string(),
                default: None,
                description: description.to_string(),
            }
        }
    }
    .undocumented_as_empty()
}

impl Argument {
    /// ROS says `undocumented` where ROS 2 says nothing.
    fn undocumented_as_empty(mut self) -> Self {
        if self.description == "undocumented" {
            self.description.clear();
        }
        self
    }
}

#[cfg(test)]
mod tests;
