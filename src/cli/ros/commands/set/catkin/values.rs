//! The flags of `rbm set catkin`: what Tab offers for each, what goes into
//! the configuration for it, and how what the file has is shown, as the flags
//! would be typed to write it.
//!
//! A completer offers every value there is, whatever was typed. What fits is
//! decided for all candidates at once, in the completion engine, as for the
//! flags of `rbm set ros2`. A value says when the file has the key set already.

use std::ffi::OsStr;

use clap::builder::StyledStr;
use clap_complete::engine::{ArgValueCompleter, CompletionCandidate};

use super::super::values::{as_typed, in_the_file, offered};
use crate::cli::args::{CatkinSettings, Switch};
use crate::cli::completions::engine::values::{before, line, selected};
use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::catkin::config::Config;
use crate::cli::ros::catkin::options::{self, Key, Takes};
use crate::cli::ros::colcon::sources;
use crate::cli::ros::yaml::Value;

/// What the flags ask of the file: each key with the value to set it to.
/// Only what was given is in it, and `off` is what catkin starts with.
pub(super) fn entries(settings: &CatkinSettings) -> CliResult<Vec<(String, Value)>> {
    let mut wanted = Vec::new();
    for (given, key) in [
        (settings.install, "install"),
        (settings.isolate_install, "isolate_install"),
    ] {
        if let Some(switch) = given {
            wanted.push((key.to_string(), Value::Bool(switch == Switch::On)));
        }
    }
    // How many packages at once, as catkin keeps it: what it tells make.
    if let Some(jobs) = &settings.jobs {
        let value = if only_off(jobs) {
            Value::Seq(Vec::new())
        } else {
            Value::Seq(vec![Value::Str(format!("-j{}", number(jobs)?))])
        };
        wanted.push(("jobs_args".to_string(), value));
    }
    for (named, key) in [
        (&settings.buildlist, "whitelist"),
        (&settings.skiplist, "blacklist"),
    ] {
        if !named.is_empty() {
            let value = match named.as_slice() {
                [only] if only.eq_ignore_ascii_case("off") => Value::Seq(Vec::new()),
                _ => Value::Seq(named.iter().map(|name| Value::Str(name.clone())).collect()),
            };
            wanted.push((key.to_string(), value));
        }
    }
    for (line, key) in [
        (&settings.cmake_args, "cmake_args"),
        (&settings.make_args, "make_args"),
        (&settings.catkin_make_args, "catkin_make_args"),
    ] {
        if let Some(line) = line {
            let value = if only_off(line) {
                Value::Seq(Vec::new())
            } else {
                Value::Seq(words(line)?)
            };
            wanted.push((key.to_string(), value));
        }
    }
    // Each pair of `--option`: the name of a key, then what it takes.
    for pair in settings.option.chunks(2) {
        let Some(key) = options::named(&pair[0]) else {
            return Err(CliError::with_help(
                format!(
                    "'{}' is not a key of the configuration of catkin that rbm knows",
                    pair[0]
                ),
                "Tab after `--option` offers the ones it does".to_string(),
            ));
        };
        wanted.push((key.name.to_string(), taken(key, &pair[1])?));
    }
    Ok(wanted)
}

/// `off`, and nothing else in what was typed.
fn only_off(text: &str) -> bool {
    text.eq_ignore_ascii_case("off")
}

/// What `--option` asks of the file for a key: the value in the shape catkin
/// reads it in, as it refuses any other.
fn taken(key: &Key, value: &str) -> CliResult<Value> {
    let off = only_off(value);
    match key.takes {
        Takes::Flag => Ok(match value {
            "on" => Value::Bool(true),
            _ if off => Value::Bool(false),
            other => return Err(CliError::failure(format!("'{other}' is not on or off"))),
        }),
        Takes::OneOf(words) => Ok(match words.iter().find(|word| **word == value) {
            Some(word) => Value::Str((*word).to_string()),
            None if off => key.default(),
            None => {
                return Err(CliError::failure(format!(
                    "'{value}' is not one of: {}, or off",
                    words.join(", ")
                )));
            }
        }),
        // A path, or another profile: what catkin starts with takes it back.
        Takes::Word => Ok(if off {
            key.default()
        } else {
            Value::Str(value.to_string())
        }),
        Takes::Packages | Takes::Words => Ok(if off {
            Value::Seq(Vec::new())
        } else {
            Value::Seq(words(value)?)
        }),
    }
}

/// What the file has for `key`, as `rbm set catkin` would be typed to write
/// it: `--install`, `--jobs 4`, `--cmake-args -DA=1`, or, for a key with no
/// flag of its own, `--option devel_layout merged`.
pub(in crate::cli) fn typed(key: &str, value: &Value) -> String {
    let flag = || format!("--{}", key.replace('_', "-"));
    let typed = || as_typed(value).unwrap_or_else(|| value.shown());
    match key {
        "install" | "isolate_install" => match value {
            Value::Bool(true) => flag(),
            Value::Bool(false) => format!("{} off", flag()),
            _ => format!("--option {key} {}", value.shown()),
        },
        // `-j4` and nothing else is the one flag; anything else is the key.
        "jobs_args" => match value {
            Value::Seq(words) => match words.as_slice() {
                [Value::Str(jobs)] => match jobs.strip_prefix("-j") {
                    Some(number)
                        if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) =>
                    {
                        format!("--jobs {number}")
                    }
                    _ => format!("--option {key} {}", value.shown()),
                },
                [] => "--jobs off".to_string(),
                _ => format!("--option {key} {}", value.shown()),
            },
            _ => format!("--option {key} {}", value.shown()),
        },
        "whitelist" => match value {
            Value::Seq(words) if words.is_empty() => "--buildlist off".to_string(),
            _ => format!("--buildlist {}", typed()),
        },
        "blacklist" => match value {
            Value::Seq(words) if words.is_empty() => "--skiplist off".to_string(),
            _ => format!("--skiplist {}", typed()),
        },
        "cmake_args" | "make_args" | "catkin_make_args" => match value {
            Value::Seq(words) if words.is_empty() => format!("{} off", flag()),
            _ => format!("{} {}", flag(), typed()),
        },
        _ => format!("--option {key} {}", value.shown()),
    }
}

/// A number of packages to build at once, as catkin takes it.
fn number(text: &str) -> CliResult<i64> {
    text.parse::<i64>()
        .ok()
        .filter(|number| *number >= 0)
        .map_or_else(
            || {
                Err(CliError::failure(format!(
                    "'{text}' is not a number of jobs for catkin: a whole number, or off"
                )))
            },
            Ok,
        )
}

/// A line of arguments as the words of it, split as a shell would.
fn words(line: &str) -> CliResult<Vec<Value>> {
    shlex::split(line)
        .map(|words| words.into_iter().map(Value::Str).collect())
        .ok_or_else(|| {
            CliError::failure(format!(
                "'{line}' does not read as arguments: a quote is not closed"
            ))
        })
}

/// What Tab offers for a flag: on, and off for what catkin starts with.
pub fn switch_completer(key: &'static str) -> ArgValueCompleter {
    offered(|| {
        vec![
            candidate(
                "on",
                "a default of every build",
                in_file(key) == Some(Value::Bool(true)),
            ),
            off(),
        ]
    })
}

/// What Tab offers for `--jobs`: as many as this machine has cores, no limit,
/// or off.
pub fn jobs_completer() -> ArgValueCompleter {
    offered(|| {
        let cores = std::thread::available_parallelism().map_or(0, |cores| cores.get());
        vec![
            candidate(
                &cores.to_string(),
                "one job per core of this machine",
                false,
            ),
            candidate("0", "no limit", false),
            off(),
        ]
    })
}

/// What Tab offers for a list of packages: those of the workspace the line
/// selects, and off.
pub fn packages_completer(key: &'static str) -> ArgValueCompleter {
    offered(|| {
        // Nothing is said of what went wrong: a completion offers candidates only.
        let in_file = in_file(key).and_then(|value| match value {
            Value::Seq(words) => Some(words),
            _ => None,
        });
        let mut candidates: Vec<CompletionCandidate> = selected(&line())
            .map(|workspace| sources::packages(&workspace.directory))
            .unwrap_or_default()
            .into_iter()
            .map(|package| {
                let now = in_file
                    .as_ref()
                    .is_some_and(|words| words.contains(&Value::Str(package.clone())));
                candidate(&package, "this workspace", now)
            })
            .collect();
        candidates.push(off());
        candidates
    })
}

/// What Tab offers for `--option`: the keys of the configuration by the name
/// the file gives them, and for the one named what it takes.
pub fn option_completer() -> ArgValueCompleter {
    ArgValueCompleter::new(|_: &OsStr| {
        let before: Vec<String> = before()
            .iter()
            .map(|word| word.to_string_lossy().into_owned())
            .collect();
        // After `--option` a name is typed, after the name its value.
        let named = before
            .len()
            .checked_sub(2)
            .filter(|&at| before[at] == "--option")
            .map(|at| before[at + 1].as_str());
        let Some(name) = named else {
            // What the file has set is said to be.
            let file = config().and_then(|config| config.read().ok());
            return options::KEYS
                .iter()
                .map(|key| {
                    let mut help = StyledStr::from(key.help);
                    if file
                        .as_ref()
                        .and_then(|file| file.get(key.name))
                        .is_some_and(|value| *value != key.default())
                    {
                        help.push_str(", as in the file");
                    }
                    CompletionCandidate::new(key.name).help(Some(help))
                })
                .collect();
        };
        options::named(name).map_or_else(Vec::new, offered_by)
    })
}

/// What a key takes after `--option`: what its flag offers, and off for what
/// catkin starts with.
fn offered_by(key: &Key) -> Vec<CompletionCandidate> {
    let now = in_file(key.name);
    match key.takes {
        Takes::Flag => vec![
            candidate(
                "on",
                "a default of every build",
                now == Some(Value::Bool(true)),
            ),
            off(),
        ],
        Takes::OneOf(words) => words
            .iter()
            .copied()
            .map(|word: &str| {
                candidate(
                    word,
                    if word == "linked" {
                        "what catkin starts with"
                    } else {
                        "as catkin takes it"
                    },
                    matches!(&now, Some(Value::Str(set)) if set == word),
                )
            })
            .chain([off()])
            .collect(),
        // Another profile of the workspace, for what this one does not set.
        Takes::Word if key.name == "extends" => config()
            .map(|config: Config| config.others())
            .unwrap_or_default()
            .into_iter()
            .map(|profile: String| {
                candidate(
                    &profile,
                    "a profile of this workspace",
                    matches!(&now, Some(Value::Str(set)) if *set == profile),
                )
            })
            .chain([off()])
            .collect(),
        Takes::Word => vec![off()],
        // The packages of the workspace the line selects.
        Takes::Packages => packages_completer_values(key.name),
        Takes::Words => vec![off()],
    }
}

/// The packages of the workspace the line selects, as [`packages_completer`]
/// offers them.
fn packages_completer_values(key: &str) -> Vec<CompletionCandidate> {
    // Nothing is said of what went wrong: a completion offers candidates only.
    let in_file = in_file(key).and_then(|value| match value {
        Value::Seq(words) => Some(words),
        _ => None,
    });
    let mut candidates: Vec<CompletionCandidate> = selected(&line())
        .map(|workspace| sources::packages(&workspace.directory))
        .unwrap_or_default()
        .into_iter()
        .map(|package| {
            let now = in_file
                .as_ref()
                .is_some_and(|words| words.contains(&Value::Str(package.clone())));
            candidate(&package, "this workspace", now)
        })
        .collect();
    candidates.push(off());
    candidates
}

/// What Tab offers for what takes anything: off, for what catkin starts with.
pub fn off_completer() -> ArgValueCompleter {
    offered(|| vec![off()])
}

/// The configuration of the workspace the command line being completed selects.
fn config() -> Option<Config> {
    Config::at(&selected(&line())?.directory).ok()
}

/// The key as the file has it now, read as catkin reads it.
fn in_file(key: &str) -> Option<Value> {
    config()?.read().ok()?.get(key).cloned()
}

fn candidate(value: &str, told: &str, now: bool) -> CompletionCandidate {
    in_the_file(value, told, now)
}

fn off() -> CompletionCandidate {
    in_the_file("off", "what catkin starts with", false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flag(value: Option<Switch>) -> CatkinSettings {
        CatkinSettings {
            install: value,
            ..CatkinSettings::default()
        }
    }

    fn words(values: &[&str]) -> Value {
        Value::Seq(
            values
                .iter()
                .map(|value| Value::Str(value.to_string()))
                .collect(),
        )
    }

    fn empty() -> Value {
        Value::Seq(Vec::new())
    }

    #[test]
    fn a_flag_is_true_when_on_and_what_catkin_starts_with_when_off() {
        assert_eq!(
            vec![("install".to_string(), Value::Bool(true))],
            entries(&flag(Some(Switch::On))).unwrap()
        );
        let mut settings = flag(Some(Switch::Off));
        settings.isolate_install = Some(Switch::On);
        assert_eq!(
            vec![
                ("install".to_string(), Value::Bool(false)),
                ("isolate_install".to_string(), Value::Bool(true)),
            ],
            entries(&settings).unwrap()
        );
        // What was not given is not asked for.
        assert!(entries(&CatkinSettings::default()).unwrap().is_empty());
    }

    #[test]
    fn what_the_flags_name_goes_into_the_keys_catkin_keeps() {
        let mut settings = flag(None);
        settings.jobs = Some("4".to_string());
        settings.buildlist = vec!["a".to_string(), "b".to_string()];
        settings.skiplist = vec!["c".to_string()];
        settings.cmake_args = Some("-DA=1 \"-DB=2 3\"".to_string());
        settings.make_args = Some("-j2".to_string());
        settings.catkin_make_args = Some("tests".to_string());
        assert_eq!(
            vec![
                ("jobs_args".to_string(), words(&["-j4"])),
                ("whitelist".to_string(), words(&["a", "b"])),
                ("blacklist".to_string(), words(&["c"])),
                ("cmake_args".to_string(), words(&["-DA=1", "-DB=2 3"])),
                ("make_args".to_string(), words(&["-j2"])),
                ("catkin_make_args".to_string(), words(&["tests"])),
            ],
            entries(&settings).unwrap()
        );

        // Off is what catkin starts with.
        let mut settings = flag(None);
        settings.jobs = Some("off".to_string());
        settings.buildlist = vec!["off".to_string()];
        settings.skiplist = vec!["off".to_string()];
        settings.cmake_args = Some("off".to_string());
        settings.make_args = Some("OFF".to_string());
        settings.catkin_make_args = Some("off".to_string());
        assert_eq!(
            vec![
                ("jobs_args".to_string(), empty()),
                ("whitelist".to_string(), empty()),
                ("blacklist".to_string(), empty()),
                ("cmake_args".to_string(), empty()),
                ("make_args".to_string(), empty()),
                ("catkin_make_args".to_string(), empty()),
            ],
            entries(&settings).unwrap()
        );
    }

    #[test]
    fn every_key_of_the_configuration_goes_in_by_its_name() {
        // Each in the shape the file reads it in; a dash for an underscore
        // goes, and off is what catkin starts with.
        let mut settings = flag(None);
        settings.option = [
            "use-env-cache",
            "on",
            "devel_layout",
            "merged",
            "build_space",
            "/tmp/build",
            "extend_path",
            "off",
            "extends",
            "robot",
            "whitelist",
            "demo_nodes_py",
            "licenses",
            "Apache-2.0",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            vec![
                ("use_env_cache".to_string(), Value::Bool(true)),
                ("devel_layout".to_string(), Value::Str("merged".to_string())),
                (
                    "build_space".to_string(),
                    Value::Str("/tmp/build".to_string())
                ),
                ("extend_path".to_string(), Value::Null),
                ("extends".to_string(), Value::Str("robot".to_string())),
                ("whitelist".to_string(), words(&["demo_nodes_py"])),
                ("licenses".to_string(), words(&["Apache-2.0"])),
            ],
            entries(&settings).unwrap()
        );
    }

    #[test]
    fn what_makes_no_sense_to_catkin_is_refused_before_anything_is_written() {
        for (name, value, said) in [
            (
                "no_such_key",
                "on",
                "is not a key of the configuration of catkin",
            ),
            ("install", "maybe", "is not on or off"),
            (
                "devel_layout",
                "flat",
                "is not one of: linked, merged, isolated, or off",
            ),
        ] {
            let mut settings = flag(None);
            settings.option = vec![name.to_string(), value.to_string()];
            let error = entries(&settings).unwrap_err();
            assert!(error.message().contains(said), "{}", error.message());
        }

        let mut settings = flag(None);
        settings.jobs = Some("many".to_string());
        assert!(
            entries(&settings)
                .unwrap_err()
                .message()
                .contains("a whole number, or off")
        );

        let mut settings = flag(None);
        settings.cmake_args = Some("-DA=\"unclosed".to_string());
        assert!(
            entries(&settings)
                .unwrap_err()
                .message()
                .contains("a quote is not closed")
        );
    }

    #[test]
    fn the_file_is_shown_as_it_would_be_typed() {
        // With the flag of its own where there is one, with `--option` for
        // every other key, and as the file has it for what a flag cannot write.
        for (key, value, shown) in [
            ("install", Value::Bool(true), "--install"),
            ("install", Value::Bool(false), "--install off"),
            ("isolate_install", Value::Bool(true), "--isolate-install"),
            ("jobs_args", words(&["-j4"]), "--jobs 4"),
            ("jobs_args", empty(), "--jobs off"),
            (
                "jobs_args",
                words(&["-j4", "-l8"]),
                "--option jobs_args [-j4, -l8]",
            ),
            ("whitelist", words(&["a", "b c"]), "--buildlist a 'b c'"),
            ("whitelist", empty(), "--buildlist off"),
            ("blacklist", words(&["c"]), "--skiplist c"),
            ("cmake_args", words(&["-DA=1"]), "--cmake-args -DA=1"),
            ("cmake_args", empty(), "--cmake-args off"),
            (
                "devel_layout",
                Value::Str("merged".to_string()),
                "--option devel_layout merged",
            ),
            ("extend_path", Value::Null, "--option extend_path null"),
        ] {
            assert_eq!(shown, typed(key, &value), "{key}");
        }
    }
}
