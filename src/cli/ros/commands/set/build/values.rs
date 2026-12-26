//! The flags of `rbm set build`: what Tab offers for each, and what goes into
//! the file of colcon for it.
//!
//! A completer offers every value there is, whatever was typed. What fits is
//! decided for all candidates at once, in the completion engine, as for the
//! flags of `rbm set ros2`. A value says when the file has the option set already.

use clap::builder::StyledStr;
use clap_complete::engine::{ArgValueCompleter, CompletionCandidate};

use super::super::values::offered;
use crate::cli::args::{BuildSettings, Executor, Switch};
use crate::cli::completions::current_account;
use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::colcon::defaults::{self, Value, key};

/// What the flags ask of the file: each option with the value to set it to,
/// or with `None` to take it out. Only what was given is in it.
pub(super) fn entries(settings: &BuildSettings) -> CliResult<Vec<(String, Option<Value>)>> {
    let mut wanted = Vec::new();
    for (given, name) in [
        (settings.symlink_install, "--symlink-install"),
        (settings.merge_install, "--merge-install"),
        (settings.continue_on_error, "--continue-on-error"),
    ] {
        if let Some(switch) = given {
            // A flag is a default when it is in the file, and no default when
            // it is not: `false` would only be what colcon starts with.
            let on = (switch == Switch::On).then_some(Value::Bool(true));
            wanted.push((key(name), on));
        }
    }
    if let Some(executor) = settings.executor {
        let value = match executor {
            Executor::Parallel => Some(Value::Str("parallel".to_string())),
            Executor::Sequential => Some(Value::Str("sequential".to_string())),
            Executor::Off => None,
        };
        wanted.push((key("--executor"), value));
    }
    // What takes a word takes `off` as well, to be taken out.
    if let Some(workers) = &settings.parallel_workers {
        let value = match workers.as_str() {
            "off" => None,
            text => Some(Value::Int(number(text)?)),
        };
        wanted.push((key("--parallel-workers"), value));
    }
    if let Some(arguments) = &settings.cmake_args {
        let value = match arguments.as_str() {
            "off" => None,
            line => Some(Value::Seq(words(line)?)),
        };
        wanted.push((key("--cmake-args"), value));
    }
    if let Some(target) = &settings.cmake_target {
        let value = match target.as_str() {
            "off" => None,
            target => Some(Value::Str(target.to_string())),
        };
        wanted.push((key("--cmake-target"), value));
    }
    Ok(wanted)
}

/// A number of packages to build at once, as colcon takes it.
fn number(text: &str) -> CliResult<i64> {
    text.parse::<i64>()
        .ok()
        .filter(|number| *number >= 0)
        .map_or_else(
            || {
                Err(CliError::failure(format!(
                    "'{text}' is not a number of parallel workers: a whole number, or off"
                )))
            },
            Ok,
        )
}

/// A line of cmake arguments as the words of it, split as a shell would.
fn words(line: &str) -> CliResult<Vec<Value>> {
    shlex::split(line)
        .map(|words| words.into_iter().map(Value::Str).collect())
        .ok_or_else(|| {
            CliError::failure(format!(
                "'{line}' does not read as cmake arguments: a quote is not closed"
            ))
        })
}

/// What Tab offers for a flag: on, and off to take it out of the file again.
pub fn switch_completer(option: &'static str) -> ArgValueCompleter {
    offered(|| {
        vec![
            word("on", "make it the default", set_in_file(option)),
            word("off", "take it out of the file", false),
        ]
    })
}

/// What Tab offers for `--executor`: the two of colcon, then off.
pub fn executor_completer() -> ArgValueCompleter {
    offered(|| {
        let now = in_file(&key("--executor")).and_then(|value| match value {
            Value::Str(word) => Some(word),
            _ => None,
        });
        vec![
            word(
                "parallel",
                "the default of colcon: every package that can be built at once",
                now.as_deref() == Some("parallel"),
            ),
            word(
                "sequential",
                "one package at a time",
                now.as_deref() == Some("sequential"),
            ),
            word("off", "take it out of the file", false),
        ]
    })
}

/// What Tab offers for `--parallel-workers`: as many as this machine has
/// cores, no limit, or off.
pub fn parallel_workers_completer() -> ArgValueCompleter {
    offered(|| {
        let cores = std::thread::available_parallelism().map_or(0, |cores| cores.get());
        vec![
            word(
                &cores.to_string(),
                "one worker per core of this machine",
                false,
            ),
            word("0", "no limit", false),
            word("off", "take it out of the file", false),
        ]
    })
}

/// What Tab offers for what takes anything: off, to take it out of the file.
pub fn off_completer() -> ArgValueCompleter {
    offered(|| vec![word("off", "take it out of the file", false)])
}

/// The option as the file has it now: the file colcon reads in this shell,
/// read as colcon reads it.
fn in_file(option: &str) -> Option<Value> {
    let home = current_account().ok()?.home;
    let text = std::fs::read_to_string(defaults::read_from(&home)).ok()?;
    Value::parse(&text).ok()?.build()?.get(option).cloned()
}

fn set_in_file(option: &str) -> bool {
    matches!(in_file(option), Some(Value::Bool(true)))
}

/// A value with what tells it apart, and the remark that the file has it.
fn word(value: &str, told: &str, now: bool) -> CompletionCandidate {
    let help = if now {
        format!("{told}, as in the file")
    } else {
        told.to_string()
    };
    CompletionCandidate::new(value).help(Some(StyledStr::from(help)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flag(value: Option<Switch>) -> BuildSettings {
        BuildSettings {
            symlink_install: value,
            ..BuildSettings::default()
        }
    }

    fn off(option: &str) -> (String, Option<Value>) {
        (option.to_string(), None)
    }

    #[test]
    fn a_flag_is_a_default_when_on_and_nothing_in_the_file_when_off() {
        assert_eq!(
            vec![("symlink-install".to_string(), Some(Value::Bool(true)))],
            entries(&flag(Some(Switch::On))).unwrap()
        );
        assert_eq!(
            vec![off("symlink-install")],
            entries(&flag(Some(Switch::Off))).unwrap()
        );
        // What was not given is not asked for.
        assert!(entries(&BuildSettings::default()).unwrap().is_empty());
    }

    #[test]
    fn what_takes_a_word_takes_off_to_be_taken_out() {
        let mut settings = flag(None);
        settings.executor = Some(Executor::Sequential);
        settings.parallel_workers = Some("4".to_string());
        settings.cmake_args = Some("-DA=1 \"-DB=2 3\"".to_string());
        settings.cmake_target = Some("install".to_string());
        assert_eq!(
            vec![
                (
                    "executor".to_string(),
                    Some(Value::Str("sequential".to_string()))
                ),
                ("parallel-workers".to_string(), Some(Value::Int(4))),
                (
                    "cmake-args".to_string(),
                    Some(Value::Seq(vec![
                        Value::Str("-DA=1".to_string()),
                        Value::Str("-DB=2 3".to_string())
                    ]))
                ),
                (
                    "cmake-target".to_string(),
                    Some(Value::Str("install".to_string()))
                ),
            ],
            entries(&settings).unwrap()
        );

        let mut settings = flag(None);
        settings.executor = Some(Executor::Off);
        settings.parallel_workers = Some("off".to_string());
        settings.cmake_args = Some("off".to_string());
        settings.cmake_target = Some("off".to_string());
        assert_eq!(
            vec![
                off("executor"),
                off("parallel-workers"),
                off("cmake-args"),
                off("cmake-target")
            ],
            entries(&settings).unwrap()
        );
    }

    #[test]
    fn what_makes_no_sense_to_colcon_is_refused_before_anything_is_written() {
        let mut settings = flag(None);
        settings.parallel_workers = Some("many".to_string());
        let error = entries(&settings).unwrap_err();
        assert!(
            error.message().contains("a whole number, or off"),
            "{}",
            error.message()
        );

        let mut settings = flag(None);
        settings.cmake_args = Some("-DA=\"unclosed".to_string());
        let error = entries(&settings).unwrap_err();
        assert!(
            error.message().contains("a quote is not closed"),
            "{}",
            error.message()
        );
    }
}
