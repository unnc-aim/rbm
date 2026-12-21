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

use crate::cli::ros::distro::Generation;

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
    let missing: Vec<String> = setup
        .iter()
        .filter(|script| !script.is_file())
        .map(|script| script.display().to_string())
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(LookError {
        message: format!(
            "workspace setup script not found: {}. Is the workspace built? (run `colcon build`)",
            missing.join(", ")
        ),
    })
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
            for prefix in paths.split(':').filter(|prefix| !prefix.is_empty()) {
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
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use tempfile::TempDir;

    use super::*;

    #[test]
    fn executables_are_the_last_word_of_each_line_once() {
        let output = concat!(
            "demo talker",
            "\n",
            "demo listener",
            "\n",
            "demo talker",
            "\n\n",
            "ros2 bag",
            "\n"
        );
        assert_eq!(
            ["talker", "listener", "bag"].map(str::to_string).to_vec(),
            parse_executables(output)
        );
        assert!(parse_executables("").is_empty());
    }

    const JAZZY: &str = "Arguments (pass arguments as '<name>:=<value>'):\n\n    'robot_name':\n        no description given\n        (default: 'anymal_c')\n\n    'count':\n        a number, 0 for ever\n        (default: 5)\n\n    'urdfFile':\n        the model to show\n";

    #[test]
    fn jazzy_lists_an_argument_on_its_own_line_with_its_default_below() {
        assert_eq!(
            vec![
                Argument {
                    name: "robot_name".to_string(),
                    default: Some("anymal_c".to_string()),
                    description: String::new(),
                },
                Argument {
                    name: "count".to_string(),
                    default: Some("5".to_string()),
                    description: "a number, 0 for ever".to_string(),
                },
                Argument {
                    name: "urdfFile".to_string(),
                    default: None,
                    description: "the model to show".to_string(),
                },
            ],
            parse_show_args(JAZZY)
        );
    }

    const HUMBLE: &str = "Arguments (pass arguments as '<name>:=<value>'):\n\n  'background_r':\n      Red color value (0-255) for background. Default: 40\n\n  'use_sim_time':  no description given\n\n  't':  a text default value: 'x y'\n\n  'bagfile':\n      no description given\n      (default value: '')\n";

    #[test]
    fn other_releases_spell_the_default_differently() {
        let parsed = parse_show_args(HUMBLE);
        let (red, time, text, bagfile) = (&parsed[0], &parsed[1], &parsed[2], &parsed[3]);
        assert_eq!(Some("40".to_string()), red.default);
        assert_eq!("Red color value (0-255) for background.", red.description);
        // On the line of its name, and without a default: it has to be given.
        assert_eq!(None, time.default);
        assert_eq!(String::new(), time.description);
        assert_eq!(Some("x y".to_string()), text.default);
        assert_eq!("a text", text.description);
        // An empty default is a default: the argument may be left out.
        assert_eq!(Some(String::new()), bagfile.default);
        assert_eq!(4, parsed.len());
    }

    #[test]
    fn a_launch_file_without_arguments_gives_none() {
        let output = "Arguments (pass arguments as '<name>:=<value>'):\n\n  No arguments.\n";
        assert!(parse_show_args(output).is_empty());
    }

    const NOETIC: &str = "Required Arguments:\n  doc_xml: Line one <b>bold</b> and more\n  empty: undocumented\nOptional Arguments:\n  number (default \"5\"): undocumented\n  with_space (default \"hello world\"): Two words: and a colon\n";

    #[test]
    fn noetic_lists_what_has_to_be_given_apart_from_the_rest() {
        assert_eq!(
            vec![
                Argument {
                    name: "doc_xml".to_string(),
                    default: None,
                    description: "Line one <b>bold</b> and more".to_string(),
                },
                Argument {
                    name: "empty".to_string(),
                    default: None,
                    description: String::new(),
                },
                Argument {
                    name: "number".to_string(),
                    default: Some("5".to_string()),
                    description: String::new(),
                },
                Argument {
                    name: "with_space".to_string(),
                    default: Some("hello world".to_string()),
                    description: "Two words: and a colon".to_string(),
                },
            ],
            parse_ros_args(NOETIC)
        );
        // Nothing to ask, and a required section whose text looks like a default.
        assert!(parse_ros_args("No arguments.\n").is_empty());
        let trick = "Required Arguments:\n  use (default \"x\") here: undocumented\n";
        assert_eq!(
            Some("use (default \"x\") here".to_string()),
            parse_ros_args(trick)
                .first()
                .map(|argument| argument.name.clone())
        );
    }

    #[test]
    fn rospack_names_a_package_by_its_directory() {
        assert_eq!(
            vec![
                ("demo_nodes".to_string(), PathBuf::from("/ws/src/demo")),
                (
                    "catkin".to_string(),
                    PathBuf::from("/opt/ros/noetic/share/catkin")
                ),
            ],
            parse_rospack("demo_nodes /ws/src/demo\ncatkin /opt/ros/noetic/share/catkin\n\n")
        );
        assert!(parse_rospack("").is_empty());
    }

    #[test]
    fn a_launch_file_is_named_by_itself_only_when_no_other_shares_the_name() {
        let root = TempDir::new().unwrap();
        let prefix = root.path().join("install/demo");
        let share = prefix.join("share/demo");
        std::fs::create_dir_all(share.join("launch/topics")).unwrap();
        std::fs::create_dir_all(share.join("config")).unwrap();
        std::fs::create_dir_all(share.join("ament_index/resource_index/packages")).unwrap();
        std::fs::write(share.join("launch/topics/talker.launch.xml"), "").unwrap();
        std::fs::write(share.join("launch/other.launch.py"), "").unwrap();
        std::fs::write(share.join("launch/notes.txt"), "").unwrap();
        std::fs::write(share.join("config/params.yaml"), "").unwrap();
        let package = Package {
            name: "demo".to_string(),
            share: share.clone(),
            generation: Generation::Ros2,
        };

        let launch = package.launch_files();
        assert_eq!(
            [
                share.join("launch/other.launch.py"),
                share.join("launch/topics/talker.launch.xml")
            ]
            .map(|path| path.display().to_string())
            .to_vec(),
            launch
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!("other.launch.py", package.launch_name(&launch[0], &launch));
        assert_eq!(
            vec![share.join("config/params.yaml")],
            package.config_files()
        );
        assert!(package.is_under(root.path()));
        assert!(!package.is_under(Path::new("/opt/ros")));

        // The same name in two places: the path tells them apart.
        std::fs::write(share.join("launch/talker.launch.xml"), "").unwrap();
        let launch = package.launch_files();
        let topics = launch
            .iter()
            .find(|path| path.ends_with("topics/talker.launch.xml"))
            .unwrap();
        assert!(package.launch_name(topics, &launch).contains("/"));
    }

    /// A ROS 1 package as `catkin_make` leaves it: built into `devel/`, next
    /// to the source directory.
    fn ros1(root: &Path) -> (tempfile::TempDir, Package) {
        let temp = TempDir::new().unwrap();
        let source = temp.path().join("ws/src/demo");
        let devel = temp.path().join("ws/devel");
        for directory in [
            source.join("launch/sub"),
            source.join("scripts"),
            devel.join("lib/demo"),
        ] {
            std::fs::create_dir_all(&directory).unwrap();
        }
        std::fs::write(source.join("launch/talker.launch"), "<launch/>\n").unwrap();
        std::fs::write(source.join("launch/sub/other.launch"), "<launch/>\n").unwrap();
        std::fs::write(source.join("launch/notes.txt"), "").unwrap();
        std::fs::write(source.join("launch/page.xml"), "").unwrap();
        std::fs::write(devel.join("lib/demo/talker"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(
            devel.join("lib/demo/talker"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        // A library next to it is not something to run, nor is a script
        // without the permission to.
        std::fs::write(devel.join("lib/demo/helper.so"), "").unwrap();
        std::fs::write(source.join("scripts/idle.py"), "").unwrap();
        std::fs::write(source.join("scripts/driver"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(
            source.join("scripts/driver"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        std::fs::write(
            temp.path().join("setup.bash"),
            format!("export CMAKE_PREFIX_PATH={}\n", devel.display()),
        )
        .unwrap();
        assert!(root.is_dir());
        (
            temp,
            Package {
                name: "demo".to_string(),
                share: source,
                generation: Generation::Ros1,
            },
        )
    }

    #[test]
    fn ros1_takes_launch_files_by_their_extension_and_executables_by_permission() {
        let root = TempDir::new().unwrap();
        let (temp, package) = ros1(root.path());
        let setup = vec![temp.path().join("setup.bash")];

        let files = package.launch_files();
        let launch: Vec<String> = files
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(vec!["other.launch", "talker.launch"], launch);
        // Only a file at the top of `launch` is known to `roslaunch` by name.
        assert_eq!("talker.launch", package.launch_name(&files[1], &files));
        assert!(
            package
                .launch_name(&files[0], &files)
                .ends_with("/launch/sub/other.launch")
        );
        assert!(package.is_under(&temp.path().join("ws")));

        // Where catkin put it comes first, as `rosrun` looks there first.
        let found = executables(&setup, &package).unwrap();
        assert_eq!(vec!["talker".to_string(), "driver".to_string()], found);
    }

    #[test]
    fn the_generation_is_what_the_setup_scripts_say() {
        let temp = TempDir::new().unwrap();
        let setup = |text: &str| {
            let path = temp.path().join("setup.bash");
            std::fs::write(&path, text).unwrap();
            vec![path]
        };
        assert_eq!(
            Generation::Ros1,
            generation(&setup("export ROS_VERSION=1\n")).unwrap()
        );
        assert_eq!(
            Generation::Ros2,
            generation(&setup("export ROS_VERSION=2\n")).unwrap()
        );
        // Before `ROS_VERSION` existed, what the setup sets says.
        assert_eq!(
            Generation::Ros1,
            generation(&setup("export ROS_PACKAGE_PATH=/opt/ros/melodic/share\n")).unwrap()
        );
        assert_eq!(
            Generation::Ros2,
            generation(&setup("export AMENT_PREFIX_PATH=/opt/ros/foxy\n")).unwrap()
        );
        assert_eq!(Generation::Ros2, generation(&setup("true\n")).unwrap());
        let missing = generation(&[temp.path().join("nowhere.bash")]).unwrap_err();
        assert!(
            missing.message.contains("setup script not found"),
            "{}",
            missing.message
        );
    }
}
