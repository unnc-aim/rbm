//! Looking into a ROS workspace through its own command line.
//!
//! Every command runs in a shell that first sources the source scripts of the
//! workspace, so the caller only passes their absolute paths. Sourcing is
//! what takes time, so what the scripts bring into the environment is read
//! once and kept for a minute; the packages, and what they have to run, are
//! then read off the filesystem the way ROS reads them. ROS 1 and ROS 2
//! answer differently, so each has a reader of its own. The parsers are pure,
//! so they are tested without ROS; the outputs they read were captured from
//! ROS 2 Jazzy and ROS 1 Noetic.

use std::collections::hash_map::DefaultHasher;
use std::ffi::OsString;
use std::hash::{Hash, Hasher};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use super::distro::Generation;

/// Why a workspace could not be looked into, in so many words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LookError {
    pub message: String,
}

type Result<T> = std::result::Result<T, LookError>;

/// What a launch file of ROS 2 ends in, without the dot: after `.launch`, or
/// anywhere below a `launch` directory.
const LAUNCH_EXTENSIONS: [&str; 4] = ["py", "xml", "yaml", "yml"];
/// What a parameter file is written in, without the dot.
const CONFIG_EXTENSIONS: [&str; 2] = ["yaml", "yml"];
/// What `roslaunch` takes.
const ROS1_LAUNCH_EXTENSIONS: [&str; 1] = ["launch"];

/// What a service keeps of the environment of the user who deploys it: the
/// little a shell needs to source the source scripts at all.
const KEPT: [&str; 6] = ["PATH", "HOME", "USER", "LOGNAME", "LANG", "LC_ALL"];

/// What a shell that sourced the source scripts is asked, all at once: each
/// variable as `NAME=value` on a line of its own, empty where it is not set.
const ASKED: &str = "for name in ROS_VERSION AMENT_PREFIX_PATH CMAKE_PREFIX_PATH ROS_PACKAGE_PATH; \
     do printf '%s=%s\\n' \"$name\" \"${!name}\"; done";

/// How long what was sourced is good for. A rebuild or an edit of the source
/// scripts is seen at once, by what it is keyed on; this is for everything
/// else, as a system upgrade.
const KEPT_FOR: Duration = Duration::from_secs(60);
/// How many sourced environments are kept, over as many workspaces as that
/// is; past them the oldest go.
const KEPT_MOST: usize = 64;

/// A package of the workspace, and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    /// Where its launch files and parameter files are, anywhere below it: the
    /// package itself for ROS 1, `share/<name>` under its prefix for ROS 2.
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

    /// The launch files of the package, by path: anywhere under its share
    /// directory, as `ros2 launch` finds one, and below a `launch` directory
    /// as before. A file that is there twice, under `launch` and elsewhere,
    /// is offered once from `launch` when the two are the same.
    pub fn launch_files(&self) -> Vec<PathBuf> {
        let files: Vec<PathBuf> = self
            .files()
            .into_iter()
            .filter(|path| self.is_launch_file(path))
            .collect();
        let under_launch = self.share.join("launch");
        files
            .iter()
            .filter(|path| {
                // Whether another of them is the copy under `launch` of this
                // one, with the same bytes.
                !files.iter().any(|other| {
                    other.as_path() != *path
                        && other.parent() == Some(under_launch.as_path())
                        && other.file_name() == path.file_name()
                        && same_bytes(other, path)
                })
            })
            .cloned()
            .collect()
    }

    /// The parameter files of the package, by path: every `*.yaml` and
    /// `*.yml` under its share directory, at any depth, that is no launch
    /// file.
    pub fn config_files(&self) -> Vec<PathBuf> {
        self.files()
            .into_iter()
            .filter(|path| !self.is_launch_file(path) && has_one_of(path, &CONFIG_EXTENSIONS))
            .collect()
    }

    /// Every file under the share directory of the package, by path. For ROS
    /// 1, whose is the package itself, past a directory that starts with a
    /// dot, as `roslaunch` looks.
    fn files(&self) -> Vec<PathBuf> {
        below(&self.share, self.generation == Generation::Ros1)
    }

    /// Whether a file under the share directory is a launch file: one named
    /// as the tutorials name one, `talker.launch.py` and the like, wherever
    /// the build installed it; one of the extensions of ROS 2 below a
    /// directory named `launch`, as before; for ROS 1, a `*.launch` file
    /// anywhere in the package.
    fn is_launch_file(&self, path: &Path) -> bool {
        if self.generation == Generation::Ros1 {
            return has_one_of(path, &ROS1_LAUNCH_EXTENSIONS);
        }
        // The extension before the last one, `launch` in `talker.launch.py`.
        let before_the_last = Path::new(path.file_stem().unwrap_or_default())
            .extension()
            .is_some_and(|extension| extension == "launch");
        (before_the_last || under_a_launch_directory(&self.share, path))
            && has_one_of(path, &LAUNCH_EXTENSIONS)
    }

    /// The executables of a ROS 2 package, by name, as `ros2 pkg executables`
    /// lists them: under `lib/<name>` of its prefix, and with the permission
    /// to run. Nothing for ROS 1, whose `rosrun` looks wider; see
    /// [`executables`].
    pub fn installed_executables(&self) -> Vec<String> {
        if self.generation == Generation::Ros1 {
            return Vec::new();
        }
        runnable_names(&without_dots(&self.prefix().join("lib").join(&self.name)))
    }

    /// What a launch file is named by: its name when it is the only file of
    /// that name under the share directory, which is what `ros2 launch` takes
    /// and, finding a name twice, refuses; its path otherwise, which `ros2
    /// launch` takes as the launch file itself. `all` is the launch files of
    /// the package, as [`launch_files`](Self::launch_files) lists them. ROS 1
    /// only knows a file at the top of `launch` by its name, and takes the
    /// path of anything below.
    pub fn launch_name(&self, file: &Path, all: &[PathBuf]) -> String {
        let name = file
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let of_that_name = |other: &Path| other.file_name() == file.file_name();
        // A copy passed over by `launch_files`, or a file that is no launch
        // file, is on the disk all the same.
        let unique = all.iter().filter(|other| of_that_name(other)).count() == 1
            && self
                .files()
                .iter()
                .filter(|other| of_that_name(other))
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

/// Whether `path` ends in one of these extensions, without the dot.
fn has_one_of(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extensions.contains(&extension))
}

/// Whether `path` is below a directory named `launch` under `root`.
fn under_a_launch_directory(root: &Path, path: &Path) -> bool {
    path.strip_prefix(root)
        .ok()
        .and_then(Path::parent)
        .is_some_and(|above| {
            above
                .components()
                .any(|component| component.as_os_str() == "launch")
        })
}

/// Whether two files have the same bytes; not so when either cannot be read.
fn same_bytes(first: &Path, second: &Path) -> bool {
    match (std::fs::read(first), std::fs::read(second)) {
        (Ok(first), Ok(second)) => first == second,
        _ => false,
    }
}

/// Every file below `directory`, by path; nothing when there is none.
fn walk(directory: &Path) -> Vec<PathBuf> {
    below(directory, false)
}

/// The same with a directory that starts with a dot left out, as ROS 2
/// leaves them out of what a package has to run.
fn without_dots(directory: &Path) -> Vec<PathBuf> {
    below(directory, true)
}

fn below(directory: &Path, past_dots: bool) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let dotted = path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with('.'));
            if !past_dots || !dotted {
                files.extend(below(&path, past_dots));
            }
        } else if path.is_file() {
            files.push(path);
        }
    }
    files.sort();
    files
}

/// Of these files the ones that may be run, by name and once each, in the
/// order they came: an executable by its permission bits, as `rosrun` and
/// `ros2 run` look for one.
fn runnable_names(paths: &[PathBuf]) -> Vec<String> {
    let mut names = Vec::new();
    for path in paths {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let runnable = std::fs::metadata(path)
            .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false);
        if runnable && !names.iter().any(|known: &String| known == name) {
            names.push(name.to_string());
        }
    }
    names
}

/// A launch argument as the command line of a release lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Argument {
    pub name: String,
    /// `None` when the argument has to be given.
    pub default: Option<String>,
    pub description: String,
}

/// Whether every source scripts is there, as a service needs them to be.
fn check(scripts: &[PathBuf]) -> Result<()> {
    let missing = missing(scripts);
    if missing.is_empty() {
        return Ok(());
    }
    Err(LookError {
        message: not_found(&missing),
    })
}

/// The source scripts that are not there, by path.
pub fn missing(scripts: &[PathBuf]) -> Vec<String> {
    scripts
        .iter()
        .filter(|script| !script.is_file())
        .map(|script| script.display().to_string())
        .collect()
}

/// What says that source scripts are not there.
pub fn not_found(missing: &[String]) -> String {
    format!(
        "workspace setup script not found: {}. Is the workspace built? (run `colcon build`)",
        missing.join(", ")
    )
}

/// A shell that first sources `scripts` and then runs what `script` says in
/// it. Nothing of the environment of this process comes along, only what a
/// service gets.
fn bash(scripts: &[PathBuf], script: &str, arguments: &[&str]) -> Result<Command> {
    check(scripts)?;
    let sources: String = scripts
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
        .arg(format!("{sources}{script}"))
        .arg("rbm")
        .args(arguments);
    command.env_clear();
    for variable in KEPT {
        if let Some(value) = std::env::var_os(variable) {
            command.env(variable, value);
        }
    }
    Ok(command)
}

/// Run a command in a shell that sourced `scripts` first, and return what it
/// printed.
pub fn run(scripts: &[PathBuf], arguments: &[&str]) -> Result<String> {
    let output = bash(scripts, "exec \"$@\"", arguments)?
        .output()
        .map_err(|error| LookError {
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
    Err(failed(&output, &arguments.join(" ")))
}

/// Why a shell that sourced the source scripts failed: what it said, cut short.
fn failed(output: &std::process::Output, asked: &str) -> LookError {
    let text = |bytes: &[u8]| plain(&String::from_utf8_lossy(bytes)).trim().to_string();
    let mut message = text(&output.stderr);
    if message.is_empty() {
        message = text(&output.stdout);
    }
    if message.starts_with("Traceback") {
        message = message.lines().last().unwrap_or_default().to_string();
    }
    LookError {
        message: format!(
            "`{asked}` failed (exit {}): {}",
            output.status.code().unwrap_or_default(),
            message.chars().take(400).collect::<String>()
        ),
    }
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

/// What the source scripts brought into the environment: all that is needed
/// to find the packages, and nothing of the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sourced {
    /// `None` where the scripts set nothing.
    pub ros_version: Option<String>,
    pub ament_prefix_path: Option<String>,
    pub cmake_prefix_path: Option<String>,
    pub ros_package_path: Option<String>,
}

impl Sourced {
    /// What `scripts` brings in. Sourcing is the slow part of looking into a
    /// workspace, so it is done at most once a minute per scripts: what the
    /// shell said is kept in `cache` for the runs that follow. `None` when
    /// there is nowhere to keep it.
    pub fn of(scripts: &[PathBuf], cache: Option<&Path>) -> Result<Self> {
        let Some(key) = key(scripts) else {
            return Self::source(scripts);
        };
        if let Some(sourced) = cache.and_then(|cache| recalled(cache, key)) {
            return Ok(sourced);
        }
        let sourced = Self::source(scripts)?;
        if let Some(cache) = cache {
            keep(cache, key, &sourced.said());
        }
        Ok(sourced)
    }

    /// By sourcing the scripts in a shell, which is what takes time.
    fn source(scripts: &[PathBuf]) -> Result<Self> {
        let output = bash(scripts, ASKED, &[])?
            .output()
            .map_err(|error| LookError {
                message: format!("could not run bash to source the workspace: {error}"),
            })?;
        if !output.status.success() {
            return Err(failed(&output, "the source scripts"));
        }
        Self::read(&String::from_utf8_lossy(&output.stdout)).ok_or_else(|| LookError {
            message: "the source scripts did not say what they bring in".to_string(),
        })
    }

    /// From what the shell said; `None` when a variable is missing from it.
    fn read(said: &str) -> Option<Self> {
        let of = |variable: &str| {
            let line = said
                .lines()
                .find(|line| line.starts_with(&format!("{variable}=")))?;
            let value = &line[variable.len() + 1..];
            Some((!value.is_empty()).then(|| value.to_string()))
        };
        Some(Self {
            ros_version: of("ROS_VERSION")?,
            ament_prefix_path: of("AMENT_PREFIX_PATH")?,
            cmake_prefix_path: of("CMAKE_PREFIX_PATH")?,
            ros_package_path: of("ROS_PACKAGE_PATH")?,
        })
    }

    /// As a shell says it, as it is kept.
    fn said(&self) -> String {
        format!(
            "ROS_VERSION={}\nAMENT_PREFIX_PATH={}\nCMAKE_PREFIX_PATH={}\nROS_PACKAGE_PATH={}\n",
            self.ros_version.as_deref().unwrap_or_default(),
            self.ament_prefix_path.as_deref().unwrap_or_default(),
            self.cmake_prefix_path.as_deref().unwrap_or_default(),
            self.ros_package_path.as_deref().unwrap_or_default(),
        )
    }

    /// Which generation the scripts bring in. ROS says it in `ROS_VERSION`;
    /// where that is too old to exist, what it sets says instead.
    pub fn generation(&self) -> Generation {
        match self.ros_version.as_deref().map(str::trim) {
            Some("1") => Generation::Ros1,
            Some("2") => Generation::Ros2,
            _ if self.ament_prefix_path.is_some() || self.ros_package_path.is_none() => {
                Generation::Ros2
            }
            _ => Generation::Ros1,
        }
    }

    /// The ROS 2 packages of the index, by name. The first prefix that has a
    /// package wins, as it does for ROS: an overlay comes before what it
    /// covers.
    fn packages(&self) -> Vec<Package> {
        let mut packages: Vec<Package> = Vec::new();
        // The last prefix on the path is the ROS installation when a
        // workspace is sourced over it.
        for prefix in self
            .ament_prefix_path
            .iter()
            .flat_map(|path| path.split(':'))
            .filter(|prefix| !prefix.is_empty())
        {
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
                        generation: Generation::Ros2,
                    });
                }
            }
        }
        packages
    }
}

/// What the source scripts bring in, kept for a minute where there is a cache
/// to keep it in; see [`Sourced::of`].
pub fn sourced(scripts: &[PathBuf]) -> Result<Sourced> {
    Sourced::of(scripts, cache_directory().as_deref())
}

/// What a sourced environment depends on, hashed to name the file it is kept
/// in: the source scripts by path and content, what colcon installed next to
/// them, and the environment they start from. `None` when a script cannot be
/// read, which is then said by the sourcing.
fn key(scripts: &[PathBuf]) -> Option<u64> {
    let mut hash = DefaultHasher::new();
    for script in scripts {
        script.hash(&mut hash);
        std::fs::read(script).ok()?.hash(&mut hash);
        installed_next_to(script).hash(&mut hash);
    }
    for variable in KEPT {
        std::env::var_os(variable).hash(&mut hash);
    }
    Some(hash.finish())
}

/// What colcon wrote down of the packages it installed next to a setup
/// script, their files by name and time: the script reads them to build the
/// prefix path, so a package built since is seen.
fn installed_next_to(script: &Path) -> Vec<(OsString, SystemTime)> {
    let Some(above) = script.parent() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(above.join("share/colcon-core/packages")) else {
        return Vec::new();
    };
    let mut installed: Vec<(OsString, SystemTime)> = entries
        .flatten()
        .filter_map(|entry| {
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((entry.file_name(), modified))
        })
        .collect();
    installed.sort();
    installed
}

/// Where what was sourced is kept between runs: `$XDG_CACHE_HOME/rbm/sourced`
/// or `~/.cache/rbm/sourced`; `None` without a home to keep it in.
fn cache_directory() -> Option<PathBuf> {
    let absolute = |path: PathBuf| path.is_absolute().then_some(path);
    std::env::var_os("XDG_CACHE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .and_then(absolute)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .and_then(absolute)
        .map(|cache| cache.join("rbm").join("sourced"))
}

/// The file what was sourced for `key` is kept in.
fn kept_as(key: u64) -> PathBuf {
    PathBuf::from(format!("{key:016x}"))
}

/// What was kept under `key`, when it is younger than a minute and whole.
fn recalled(cache: &Path, key: u64) -> Option<Sourced> {
    let path = cache.join(kept_as(key));
    let age = std::fs::metadata(&path)
        .ok()?
        .modified()
        .ok()?
        .elapsed()
        .ok()?;
    if age > KEPT_FOR {
        return None;
    }
    Sourced::read(&std::fs::read_to_string(path).ok()?)
}

/// Kept under `key` in `cache` for the runs that follow, whole or not at
/// all; where it cannot be written, it is done without.
fn keep(cache: &Path, key: u64, said: &str) {
    if std::fs::create_dir_all(cache).is_err() {
        return;
    }
    // Written beside where it goes and moved into place: a run that reads
    // meanwhile finds the old answer or the new one, never half of one.
    let scratch = cache.join(format!("{}.{}", kept_as(key).display(), std::process::id()));
    let kept = std::fs::write(&scratch, said).is_ok()
        && std::fs::rename(&scratch, cache.join(kept_as(key))).is_ok();
    if kept {
        trim(cache);
    } else {
        let _ = std::fs::remove_file(&scratch);
    }
}

/// Past what there is room for, the oldest go: workspaces come and go.
fn trim(cache: &Path) {
    let Ok(entries) = std::fs::read_dir(cache) else {
        return;
    };
    let mut kept: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    if kept.len() <= KEPT_MOST {
        return;
    }
    kept.sort();
    for (_, path) in kept.into_iter().take(KEPT_MOST / 4) {
        let _ = std::fs::remove_file(path);
    }
}

/// Every package of the workspace's index, by name. The first prefix that has
/// a package wins, as it does for ROS: an overlay comes before what it covers.
pub fn packages(scripts: &[PathBuf]) -> Result<Vec<Package>> {
    let sourced = sourced(scripts)?;
    let generation = sourced.generation();
    let mut packages = match generation {
        // `rospack` names each package by its directory, built or not.
        Generation::Ros1 => parse_rospack(&run(scripts, &["rospack", "list"])?)
            .into_iter()
            .map(|(name, share)| Package {
                name,
                share,
                generation,
            })
            .collect::<Vec<_>>(),
        Generation::Ros2 if sourced.ament_prefix_path.is_none() => {
            return Err(LookError {
                message:
                    "No ament package index is available. Source ROS 2 or build the workspace."
                        .to_string(),
            });
        }
        Generation::Ros2 => sourced.packages(),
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

/// The executables of a package, by name: for ROS 2 those that `ros2 run`
/// finds under its prefix, for ROS 1 whatever `rosrun` would.
pub fn executables(scripts: &[PathBuf], package: &Package) -> Result<Vec<String>> {
    Ok(executables_of(&sourced(scripts)?, package))
}

fn executables_of(sourced: &Sourced, package: &Package) -> Vec<String> {
    if package.generation == Generation::Ros2 {
        return package.installed_executables();
    }
    // ROS 1: where catkin puts them, `lib/<name>` under every prefix on the
    // path, and then anywhere in the package itself.
    let mut directories: Vec<PathBuf> = sourced
        .cmake_prefix_path
        .iter()
        .flat_map(|path| path.split(':'))
        .filter(|prefix| !prefix.is_empty())
        .map(|prefix| Path::new(prefix).join("lib").join(&package.name))
        .filter(|directory| directory.is_dir())
        .collect();
    directories.push(package.share.clone());
    let files: Vec<PathBuf> = directories
        .into_iter()
        .flat_map(|directory| walk(&directory))
        .collect();
    runnable_names(&files)
}

/// The arguments of a launch file, as the command line of the release lists
/// them. `file` is what names it: its name, or its path when another has the
/// same. `ros2 launch` takes a path as the launch file itself, with no
/// package before it, and a name after its package.
pub fn launch_arguments(
    scripts: &[PathBuf],
    package: &Package,
    file: &str,
) -> Result<Vec<Argument>> {
    if package.generation == Generation::Ros2 {
        let command = if file.contains('/') {
            vec!["ros2", "launch", file, "--show-args"]
        } else {
            vec!["ros2", "launch", &package.name, file, "--show-args"]
        };
        return Ok(parse_show_args(&run(scripts, &command)?));
    }
    let named = if file.contains('/') {
        vec!["roslaunch", "--ros-args", file]
    } else {
        vec!["roslaunch", "--ros-args", &package.name, file]
    };
    Ok(parse_ros_args(&run(scripts, &named)?))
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
