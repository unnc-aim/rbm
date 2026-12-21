//! Candidates that come from the workspace: its config file and, above all,
//! its services, so that `rbm start <Tab>` lists what the Makefile used to
//! offer as `make start-<service>`.
//!
//! A completer is handed the half-typed word only. Which `rbm.toml` is meant
//! is read from the command line being completed, so `--config path` and
//! `--user` work too.
//!
//! Matching is left generous here (prefix, substring, or in-order letters) and
//! decided in [`super::matching::ranked`]: exact matches come first, and fuzzy
//! ones only show up when nothing starts with what was typed.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use clap::builder::StyledStr;
use clap_complete::engine::{ArgValueCompleter, CompletionCandidate, PathCompleter};

use crate::cli::ros::config::{FILE_NAME, Family, SYSTEM_FILE, Workspace};

/// Config files, as `clap` completes paths, cut down to directories and the
/// files that have the name rbm looks for.
pub fn config_file_completer() -> ArgValueCompleter {
    ArgValueCompleter::new(PathCompleter::any().filter(|path: &Path| {
        path.is_dir() || path.file_name().is_some_and(|name| name == FILE_NAME)
    }))
}

pub fn service_completer() -> ArgValueCompleter {
    ArgValueCompleter::new(complete_services)
}

/// The services of the family, this workspace's first, each with what tells it
/// apart: its description or its command, and the file it comes from when that
/// is another one.
pub fn complete_services(current: &OsStr) -> Vec<CompletionCandidate> {
    let Some(family) = family() else {
        return Vec::new();
    };
    let mut candidates = Vec::new();
    for workspace in family.members() {
        let elsewhere = !family.tree.iter().any(|own| own.key() == workspace.key());
        for unit in workspace.units() {
            if !might_match(&unit.name, current) {
                continue;
            }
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

/// The family the command line being completed acts on.
fn family() -> Option<Family> {
    let words: Vec<OsString> = std::env::args_os().skip(1).collect();
    let words = match words.iter().position(|word| word == "--") {
        Some(position) => &words[position + 1..],
        None => &words[..0],
    };
    let workspace = match scoping(words) {
        Selection::Nearest => Workspace::nearest(&std::env::current_dir().ok()?).ok()?,
        Selection::Config(path) => return Family::alone(Workspace::open(&path).ok()?).into(),
        Selection::Global => Workspace::open(Path::new(SYSTEM_FILE)).ok()?,
        Selection::User => {
            let account = crate::cli::completions::current_account().ok()?;
            Workspace::open(&account.home.join(FILE_NAME)).ok()?
        }
    };
    Family::from(workspace).ok()
}

/// Whether `candidate` could be what is being typed: it starts with it,
/// contains it, or contains its letters in order.
fn might_match(candidate: &str, current: &OsStr) -> bool {
    super::matching::score(candidate, &current.to_string_lossy()) != super::matching::Match::None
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
}
