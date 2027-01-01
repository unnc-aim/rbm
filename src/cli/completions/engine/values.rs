//! Candidates that come from the workspace: its config file and, above all,
//! its services, so that `rbm start <Tab>` lists what the Makefile used to
//! offer as `make start-<service>`.
//!
//! A completer is handed the half-typed word only. Which `rbm.toml` is meant
//! is read from the command line being completed, so `--config path` and
//! `--user` work too.
//!
//! A completer offers everything it has, whatever was typed, and leaves the
//! matching to [`super::matching::ranked`]: exact matches come first, and
//! fuzzy ones only show up when nothing starts with what was typed. That is
//! also how the engine knows a value belongs where nothing fitted, and keeps
//! the options out of its place.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use clap::builder::StyledStr;
use clap_complete::engine::{ArgValueCompleter, CompletionCandidate, PathCompleter};

use crate::cli::ros::commands::build::Tool;
use crate::cli::ros::config::{FILE_NAME, Family, SYSTEM_FILE, Workspace};

/// Config files, as `clap` completes paths, cut down to directories and the
/// files that have the name rbm looks for.
pub fn config_file_completer() -> ArgValueCompleter {
    ArgValueCompleter::new(PathCompleter::any().filter(|path: &Path| {
        path.is_dir() || path.file_name().is_some_and(|name| name == FILE_NAME)
    }))
}

/// Directories, for an option that stages files under a root.
pub fn directory_completer() -> ArgValueCompleter {
    ArgValueCompleter::new(PathCompleter::dir())
}

/// What is registered below the selected workspace, for `rbm submodule
/// status` and `remove`; the directories below it, for `add`.
pub fn submodule_completer() -> ArgValueCompleter {
    ArgValueCompleter::new(complete_submodule)
}

fn complete_submodule(_: &OsStr) -> Vec<CompletionCandidate> {
    let words = line();
    let Some(workspace) = selected(&words) else {
        return Vec::new();
    };
    // `rbm submodule add` takes a directory below the workspace; the others
    // take what the file registers.
    let adding = words
        .windows(2)
        .any(|pair| pair[0].to_str() == Some("submodule") && pair[1].to_str() == Some("add"));
    if adding {
        directories(&workspace)
    } else {
        registered(&workspace)
    }
}

/// The entries of the workspace's list, each with what stands in it.
fn registered(workspace: &Workspace) -> Vec<CompletionCandidate> {
    use crate::cli::ros::commands::submodule;
    workspace
        .file
        .submodules
        .iter()
        .map(|entry| {
            let told = submodule::told(&workspace.directory.join(entry));
            CompletionCandidate::new(entry.to_string_lossy().into_owned())
                .help(Some(StyledStr::from(told)))
        })
        .collect()
}

/// The directories below the workspace as typed from here, each with what
/// stands in it.
fn directories(workspace: &Workspace) -> Vec<CompletionCandidate> {
    use crate::cli::ros::commands::submodule;
    let here = std::env::current_dir().unwrap_or_else(|_| workspace.directory.clone());
    submodule::below(workspace)
        .into_iter()
        .map(|directory| {
            let told = if directory.join(FILE_NAME).is_file() {
                submodule::told(&directory)
            } else {
                format!("no {FILE_NAME}")
            };
            CompletionCandidate::new(
                relative_from(&here, &directory)
                    .to_string_lossy()
                    .into_owned(),
            )
            .help(Some(StyledStr::from(told)))
        })
        .collect()
}

/// `target` as a path from `base`, the way it would be typed at `base`.
fn relative_from(base: &Path, target: &Path) -> PathBuf {
    let shared = base
        .components()
        .zip(target.components())
        .take_while(|(base, target)| base == target)
        .count();
    let mut path: PathBuf = base.components().skip(shared).map(|_| "..").collect();
    path.extend(target.components().skip(shared));
    // Here itself, which is a directory too.
    if path.as_os_str().is_empty() {
        return PathBuf::from(".");
    }
    path
}

pub fn service_completer() -> ArgValueCompleter {
    ArgValueCompleter::new(complete_services)
}

/// The services of the family, this workspace's first, each with what tells it
/// apart: its description or its command, and the file it comes from when that
/// is another one.
fn complete_services(_: &OsStr) -> Vec<CompletionCandidate> {
    let Some(family) = family() else {
        return Vec::new();
    };
    let mut candidates = Vec::new();
    for workspace in family.members() {
        let elsewhere = !family.tree.iter().any(|own| own.key() == workspace.key());
        for unit in workspace.units() {
            let told = unit
                .description
                .clone()
                .unwrap_or_else(|| unit.command.clone());
            let help = if elsewhere {
                format!("{told} (from {})", workspace.path.display())
            } else {
                told
            };
            candidates.push(CompletionCandidate::new(unit.name).help(Some(StyledStr::from(help))));
        }
    }
    candidates
}

/// What the word being typed takes when it goes to the build tool, after the
/// `--` of `rbm build`: the options of `colcon build`, or of `catkin build`
/// where the workspace selected is one catkin keeps, each with what it does;
/// where one takes packages, the packages of the workspace; where one takes a
/// word, those words. `None` everywhere else on a command line.
///
/// clap gets lost there: the services take as many words as are given, so it
/// never comes to the options of the tool, and keeps asking for services. This
/// reads the line itself, candidates unfiltered: [`super::matching::ranked`]
/// does the matching, as for every completer.
pub fn to_build_tool(line: &[OsString]) -> Option<Vec<CompletionCandidate>> {
    let escape = escape(line)?;
    // The `--` itself being typed is the beginning of an option of rbm, which
    // clap completes.
    if escape + 1 == line.len() {
        return None;
    }
    let passed = &line[escape + 1..];
    let typed = passed.last()?.to_string_lossy().into_owned();
    // bash breaks `--executor=pa` at the `=`; by now the word is whole again,
    // and what is offered for it is made whole the same way.
    let (typed, whole) = match typed.split_once('=') {
        Some((option, value)) if option.starts_with('-') => {
            (value.to_string(), Some(format!("{option}=")))
        }
        _ => (typed, None),
    };
    // What builds the workspace selected says what its options are.
    let catkin =
        selected(line).is_some_and(|workspace| Tool::of(&workspace.directory) == Tool::Catkin);
    Some(if catkin {
        catkin_options(line, passed, &typed, whole.as_deref())
    } else {
        colcon_options(line, passed, &typed, whole)
    })
}

/// The packages of the workspace selected, for an option that takes some.
fn packages(line: &[OsString]) -> Vec<String> {
    use crate::cli::ros::colcon::sources;
    selected(line)
        .map(|workspace| sources::packages(&workspace.directory))
        .unwrap_or_default()
}

/// What colcon takes: nothing without an option, so an option comes next
/// wherever nothing is pending.
fn colcon_options(
    line: &[OsString],
    passed: &[OsString],
    typed: &str,
    whole: Option<String>,
) -> Vec<CompletionCandidate> {
    use crate::cli::ros::colcon::options::HANDLERS;
    use crate::cli::ros::colcon::options::Takes;
    let takes = match &whole {
        // An option written with its `=`: what it takes, and nothing for one
        // that is not among those rbm knows.
        Some(option) => crate::cli::ros::colcon::options::named(option.trim_end_matches('='))
            .map_or(Takes::Words, |setting| setting.takes),
        // An option started by hand is completed as one.
        None if typed.starts_with('-') => return every_colcon_option(""),
        None => colcon_pending(&passed[..passed.len() - 1]),
    };
    let whole = whole.unwrap_or_default();
    let values: Vec<String> = match takes {
        // Nothing is said of what went wrong: a completion offers candidates only.
        Takes::Packages => packages(line),
        Takes::OneOf(words) => words.iter().map(|word| word.to_string()).collect(),
        // Each of them, to switch on and to switch off.
        Takes::Handlers => HANDLERS
            .iter()
            .flat_map(|(name, _, _)| [format!("{name}+"), format!("{name}-")])
            .collect(),
        // Nothing is pending, as after `--symlink-install`: the options again.
        Takes::Nothing => return every_colcon_option(&whole),
        Takes::Number | Takes::Word | Takes::Words => Vec::new(),
    };
    values
        .into_iter()
        .map(|value| CompletionCandidate::new(format!("{whole}{value}")))
        .collect()
}

/// The options of `colcon build`, each with what it does, as `whole` and
/// itself.
fn every_colcon_option(whole: &str) -> Vec<CompletionCandidate> {
    crate::cli::ros::colcon::options::BUILD
        .iter()
        .map(|setting| {
            CompletionCandidate::new(format!("{whole}{}", setting.name))
                .help(Some(StyledStr::from(setting.help)))
        })
        .collect()
}

/// What the option before the word being typed takes: the last one given,
/// while it still takes more.
fn colcon_pending(before: &[OsString]) -> crate::cli::ros::colcon::options::Takes {
    use crate::cli::ros::colcon::options::{self, Takes};
    let mut taking = Takes::Nothing;
    for word in before {
        let word = word.to_string_lossy();
        // `--executor=parallel` carries its word along: it takes no second one.
        let (word, carried) = match word.split_once('=') {
            Some((option, _)) => (option, true),
            None => (word.as_ref(), false),
        };
        match options::named(word) {
            Some(setting) => {
                taking = if carried && setting.takes.one() {
                    Takes::Nothing
                } else {
                    setting.takes
                }
            }
            // One word is all that `--executor` and the like take.
            None if taking.one() => taking = Takes::Nothing,
            None => {}
        }
    }
    taking
}

/// What catkin takes: its packages are named without an option, so a word
/// that is none is one of them; what `--cmake-args` and the like collect is
/// left to be typed, up to a `--`.
fn catkin_options(
    line: &[OsString],
    passed: &[OsString],
    typed: &str,
    whole: Option<&str>,
) -> Vec<CompletionCandidate> {
    use crate::cli::ros::catkin::build::{self, Takes};
    let takes = match whole {
        Some(option) => {
            build::named(option.trim_end_matches('=')).map_or(Takes::Words, |setting| setting.takes)
        }
        None if typed.starts_with('-') => return every_catkin_option(""),
        None => catkin_pending(&passed[..passed.len() - 1]),
    };
    let whole = whole.unwrap_or_default();
    match takes {
        // A package, or a flag with its word given: an option again, or
        // another package to build.
        Takes::Nothing if typed.is_empty() => every_catkin_option(whole),
        Takes::Package | Takes::Nothing => packages(line)
            .into_iter()
            .map(|package| CompletionCandidate::new(format!("{whole}{package}")))
            .collect(),
        Takes::Number | Takes::Word | Takes::Words => Vec::new(),
    }
}

/// The options of `catkin build`, each with what it does, by the name offered,
/// as `whole` and itself.
fn every_catkin_option(whole: &str) -> Vec<CompletionCandidate> {
    crate::cli::ros::catkin::build::BUILD
        .iter()
        .map(|setting| {
            CompletionCandidate::new(format!("{whole}{}", setting.names[0]))
                .help(Some(StyledStr::from(setting.help)))
        })
        .collect()
}

/// What the option before the word being typed takes: the last one given,
/// while it still takes more. What an option collects, it collects up to a `--`.
fn catkin_pending(before: &[OsString]) -> crate::cli::ros::catkin::build::Takes {
    use crate::cli::ros::catkin::build::{self, Takes};
    let mut taking = Takes::Nothing;
    for word in before {
        let word = word.to_string_lossy();
        // `--jobs=4` carries its word along: it takes no second one.
        let (word, carried) = match word.split_once('=') {
            Some((option, _)) => (option, true),
            None => (word.as_ref(), false),
        };
        match build::named(word) {
            Some(setting) => {
                taking = if carried && setting.takes.one() {
                    Takes::Nothing
                } else {
                    setting.takes
                }
            }
            // A `--` ends what `--cmake-args` and the like collect.
            None if word == "--" => taking = Takes::Nothing,
            // One word is all that `--jobs` and the like take.
            None if taking.one() => taking = Takes::Nothing,
            None => {}
        }
    }
    taking
}

/// Where the `--` of a `rbm build` on the line stands: everything after it
/// goes to colcon.
fn escape(line: &[OsString]) -> Option<usize> {
    let mut words = line
        .iter()
        .skip(1)
        .enumerate()
        .map(|(at, word)| (at + 1, word.to_string_lossy()));
    // The command is the first word that is neither an option nor the value of
    // one: `--config`, `--color` and `-c` take a value, `-v` and `--user` none.
    let takes_value = |word: &str, name: &str| {
        word.strip_prefix(name)
            .filter(|rest| rest.is_empty())
            .is_some()
    };
    loop {
        let (_, word) = words.next()?;
        if ["--config", "--color", "-c"]
            .iter()
            .any(|name| takes_value(&word, name))
        {
            words.next();
            continue;
        }
        if word.starts_with('-') {
            continue;
        }
        return (word == "build")
            .then(|| words.find(|(_, word)| word == "--"))
            .flatten()
            .map(|(at, _)| at);
    }
}

/// The packages `rbm add` offers: those of the workspace that have something
/// to run, and with `--external` on the line what its source scripts bring in
/// from elsewhere, after them. Each with where it is.
pub fn package_completer() -> ArgValueCompleter {
    ArgValueCompleter::new(complete_packages)
}

fn complete_packages(_: &OsStr) -> Vec<CompletionCandidate> {
    use crate::cli::ros::commands::add;
    let words = line();
    let Some(workspace) = selected(&words) else {
        return Vec::new();
    };
    let external = words
        .iter()
        .any(|word| word == "--external" || word == "-e");
    // Nothing is said of what went wrong: a completion offers candidates only.
    let packages = add::found(&workspace, external)
        .map(|found| found.runnable())
        .unwrap_or_default();
    packages
        .into_iter()
        .map(|package| {
            let told = if package.is_under(&workspace.directory) {
                "this workspace".to_string()
            } else {
                format!("from {}", package.prefix().display())
            };
            CompletionCandidate::new(package.name).help(Some(StyledStr::from(told)))
        })
        .collect()
}

/// Which file the command line being completed selects.
#[derive(Debug, PartialEq, Eq)]
pub enum Selection {
    /// The nearest one, which is the default.
    Nearest,
    Config(PathBuf),
    User,
    Global,
}

/// Read `--config`, `--user` and `--global` off a command line. Its last word
/// is the one being typed: when that is the value of an option, the option
/// counts as not given yet, so that completing the value itself works.
pub fn scoping(words: &[OsString]) -> Selection {
    let typed = words.len().saturating_sub(1);
    let mut selection = Selection::Nearest;
    for (index, word) in words.iter().enumerate().take(typed) {
        let word = word.to_string_lossy();
        let value = |option: &str| {
            (word == option)
                .then(|| words.get(index + 1).filter(|_| index + 1 < typed))
                .flatten()
                .map(PathBuf::from)
        };
        if let Some(path) = value("--config")
            .or_else(|| value("-c"))
            .or_else(|| word.strip_prefix("--config=").map(PathBuf::from))
        {
            selection = Selection::Config(path);
        } else if word == "--user" {
            selection = Selection::User;
        } else if word == "--global" {
            selection = Selection::Global;
        }
    }
    selection
}

/// The words of the command line being completed, after `--`.
pub(in crate::cli) fn line() -> Vec<OsString> {
    let words: Vec<OsString> = std::env::args_os().skip(1).collect();
    match words.iter().position(|word| word == "--") {
        Some(position) => words[position + 1..].to_vec(),
        None => Vec::new(),
    }
}

/// The words of the command line before the one being completed, as
/// `line()` has them.
pub(in crate::cli) fn before() -> Vec<OsString> {
    let line = line();
    // The shells that name the word being completed count `rbm` as the first
    // word, as `line()` has it; the others leave the word being completed last.
    let before = std::env::var("_CLAP_COMPLETE_INDEX")
        .ok()
        .and_then(|index| index.parse::<usize>().ok())
        .unwrap_or_else(|| line.len().saturating_sub(1))
        .min(line.len());
    line[..before].to_vec()
}

/// The workspace the command line being completed selects.
pub(in crate::cli) fn selected(words: &[OsString]) -> Option<Workspace> {
    Some(match scoping(words) {
        Selection::Nearest => Workspace::nearest(&std::env::current_dir().ok()?).ok()?,
        Selection::Config(path) => Workspace::open(&path).ok()?,
        Selection::Global => Workspace::open(Path::new(SYSTEM_FILE)).ok()?,
        Selection::User => {
            let account = crate::cli::completions::current_account().ok()?;
            Workspace::open(&account.home.join(FILE_NAME)).ok()?
        }
    })
}

/// The family the command line being completed acts on.
fn family() -> Option<Family> {
    let words = line();
    match scoping(&words) {
        Selection::Config(_) => Family::alone(selected(&words)?).into(),
        _ => Family::from(selected(&words)?).ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<OsString> {
        // The empty last word is the one being typed.
        let mut words: Vec<OsString> = line.split(' ').map(OsString::from).collect();
        if line.ends_with(' ') {
            words.pop();
        }
        words
    }

    #[test]
    fn the_word_being_typed_is_not_taken_for_an_option_value() {
        // `rbm -c <Tab>`: no file chosen yet, so every config file is offered.
        assert_eq!(Selection::Nearest, scoping(&words("rbm -c ")));
        assert_eq!(Selection::Nearest, scoping(&words("rbm --config ")));

        // A value that is complete counts, whatever is typed after it.
        assert_eq!(
            Selection::Config(PathBuf::from("elsewhere/rbm.toml")),
            scoping(&words("rbm --config elsewhere/rbm.toml start bri"))
        );
        // The attached form carries its value in the same word.
        assert_eq!(
            Selection::Config(PathBuf::from("a.toml")),
            scoping(&words("rbm --config=a.toml start "))
        );
        assert_eq!(Selection::User, scoping(&words("rbm --user start ")));
        assert_eq!(Selection::Global, scoping(&words("rbm --global start ")));
        // The last one given wins.
        assert_eq!(
            Selection::User,
            scoping(&words("rbm --global --user start "))
        );
    }

    #[test]
    fn a_directory_is_offered_as_it_would_be_typed_from_here() {
        // Below the workspace, from below it, and from the workspace itself.
        assert_eq!(
            PathBuf::from("a/b"),
            relative_from(Path::new("/w"), Path::new("/w/a/b"))
        );
        assert_eq!(
            PathBuf::from("../a/b"),
            relative_from(Path::new("/w/c"), Path::new("/w/a/b"))
        );
        assert_eq!(
            PathBuf::from(".."),
            relative_from(Path::new("/w/c"), Path::new("/w"))
        );
        assert_eq!(
            PathBuf::from("."),
            relative_from(Path::new("/w/c"), Path::new("/w/c"))
        );
    }

    /// What a shell is offered after the `--` of `rbm build` on the line: the
    /// candidates of [`to_build_tool`], ranked by the last word as the engine
    /// does. An empty last word is the one being typed.
    fn colcon(line: &str) -> Option<Vec<String>> {
        let words: Vec<OsString> = line.split(' ').map(OsString::from).collect();
        let typed = words.last()?.to_string_lossy().into_owned();
        let candidates = to_build_tool(&words)?;
        Some(super::super::matching::ranked(
            candidates
                .into_iter()
                .map(|candidate| candidate.get_value().to_string_lossy().into_owned()),
            &typed,
        ))
    }

    #[test]
    fn after_the_dash_dash_of_build_come_the_options_of_colcon() {
        // In the order of the help page of colcon, and as options only.
        let all = colcon("rbm build -- ").unwrap();
        assert_eq!(45, all.len());
        assert!(all.iter().all(|word| word.starts_with("--")), "{all:?}");
        assert_eq!(vec!["--build-base", "--mixin"], vec![&all[0], &all[44]]);
        // By the beginning typed, after a service, and again after an option
        // that takes nothing more.
        assert_eq!(
            vec!["--symlink-install"],
            colcon("rbm build talker -- --sy").unwrap()
        );
        assert_eq!(all, colcon("rbm build -- --symlink-install ").unwrap());
        assert_eq!(all, colcon("rbm build -- --executor sequential ").unwrap());
        // An option started by hand is completed as one, wherever it stands:
        // the exact one first, then the others in the order of colcon.
        let selecting = [
            "--packages-select",
            "--packages-select-by-dep",
            "--packages-select-build-failed",
            "--packages-select-test-failures",
            "--packages-select-regex",
        ];
        assert_eq!(
            selecting,
            colcon("rbm build -- --cmake-args x --packages-select")
                .unwrap()
                .as_slice()
        );
        // A word that is no option fits nothing there.
        assert_eq!(Some(Vec::new()), colcon("rbm build -- zzz"));

        // Elsewhere on a command line clap answers.
        assert_eq!(None, colcon("rbm build --"));
        assert_eq!(None, colcon("rbm build "));
        assert_eq!(None, colcon("rbm status -- "));
        // Whatever stands before the command.
        assert_eq!(
            vec!["--symlink-install"],
            colcon("rbm -c ws/rbm.toml build --dry-run -- --sy").unwrap()
        );
        assert_eq!(
            vec!["--symlink-install"],
            colcon("rbm --color=never build -- --sy").unwrap()
        );
        assert_eq!(None, colcon("rbm -c build status -- "));
    }

    #[test]
    fn in_a_workspace_of_catkin_come_the_options_of_catkin() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().join("ws");
        std::fs::create_dir_all(workspace.join(".catkin_tools")).unwrap();
        std::fs::create_dir_all(workspace.join("src/demo")).unwrap();
        std::fs::write(
            workspace.join("src/demo/package.xml"),
            "<package><name>demo</name></package>",
        )
        .unwrap();
        std::fs::write(workspace.join("rbm.toml"), "[default]\n").unwrap();
        let file = workspace.join("rbm.toml").display().to_string();
        let catkin = |line: &str| colcon(&line.replace("{file}", &file));

        // The options in the order of the help page of catkin, by the name
        // offered; an alias is known too, and the options come after it.
        let all = catkin("rbm -c {file} build -- ").unwrap();
        assert_eq!(35, all.len());
        assert!(all.iter().all(|word| word.starts_with("--")), "{all:?}");
        assert_eq!(vec!["--workspace", "--no-notify"], vec![&all[0], &all[34]]);
        assert_eq!(all, catkin("rbm -c {file} build -- -s ").unwrap());
        // A word that is no option is a package to build.
        assert_eq!(vec!["demo"], catkin("rbm -c {file} build -- de").unwrap());
        assert_eq!(all, catkin("rbm -c {file} build -- --no-deps ").unwrap());
        // What each option takes.
        assert_eq!(Some(Vec::new()), catkin("rbm -c {file} build -- --jobs "));
        assert_eq!(
            vec!["demo"],
            catkin("rbm -c {file} build -- --start-with ").unwrap()
        );
        assert_eq!(
            vec!["--start-with=demo"],
            catkin("rbm -c {file} build -- --start-with=d").unwrap()
        );
        // What `--cmake-args` collects is left to be typed, up to a `--`.
        assert_eq!(
            Some(Vec::new()),
            catkin("rbm -c {file} build -- --cmake-args -DX=1 ")
        );
        assert_eq!(
            Some(Vec::new()),
            catkin("rbm -c {file} build -- --jobs=4 --make-args -j2 ")
        );
        assert_eq!(
            all,
            catkin("rbm -c {file} build -- --cmake-args -DX=1 -- ").unwrap()
        );
        // Without the directory catkin keeps, colcon builds and its options come.
        std::fs::remove_dir(workspace.join(".catkin_tools")).unwrap();
        assert_eq!(45, catkin("rbm -c {file} build -- ").unwrap().len());
    }

    #[test]
    fn an_option_of_colcon_is_followed_by_what_it_takes() {
        assert_eq!(
            vec!["parallel", "sequential"],
            colcon("rbm build -- --executor ").unwrap()
        );
        assert_eq!(
            vec!["sequential"],
            colcon("rbm build -- --executor seq").unwrap()
        );
        // In the form bash hands over, in which the option and its value are
        // one word again by then.
        assert_eq!(
            vec!["--executor=parallel"],
            colcon("rbm build -- --executor=pa").unwrap()
        );
        // Its word given, on its own or with its `=`, an option comes next.
        let next = colcon("rbm build -- --executor sequential --cmake-c").unwrap();
        assert_eq!(
            ["--cmake-clean-cache", "--cmake-clean-first"],
            next.as_slice()
        );
        assert_eq!(
            next,
            colcon("rbm build -- --executor=parallel --cmake-c").unwrap()
        );
        // An option that takes anything else is left to be typed, as is one
        // that rbm does not know; one word given, the options come again.
        assert_eq!(
            colcon("rbm build -- --symlink-install "),
            colcon("rbm build -- --build-base out ")
        );
        assert_eq!(Some(Vec::new()), colcon("rbm build -- --cmake-args=x"));
        assert_eq!(Some(Vec::new()), colcon("rbm build -- --unknown=x"));
    }
}
