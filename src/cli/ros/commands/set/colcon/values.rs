//! The flags of `rbm set colcon`: what Tab offers for each, and what goes into
//! the file of colcon for it.
//!
//! A completer offers every value there is, whatever was typed. What fits is
//! decided for all candidates at once, in the completion engine, as for the
//! flags of `rbm set ros2`. A value says when the file has the option set already.

use clap::builder::StyledStr;
use clap_complete::engine::{ArgValueCompleter, CompletionCandidate};

use super::super::values::offered;
use crate::cli::args::{ColconSettings, Executor, Switch};
use crate::cli::completions::current_account;
use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::colcon::defaults::{self, Value, key};

/// What an option of `colcon build` takes, and how the file tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::cli) enum Rule {
    /// A flag: a default when it is in the file, and no default when it is
    /// not, as `false` would only be what colcon starts with.
    Flag,
    /// How many packages are built at once: `parallel`, or `sequential`.
    Executor,
    /// A number of packages built at once.
    Workers,
    /// A line of arguments, as the words of it.
    Words,
    /// A word.
    Word,
}

impl Rule {
    /// What the file gets for what was typed: `None` takes the option out,
    /// as `off` does.
    pub fn taken(self, text: &str) -> CliResult<Option<Value>> {
        let off = text.eq_ignore_ascii_case("off");
        match self {
            Rule::Flag => Ok((text == "on").then_some(Value::Bool(true))),
            Rule::Executor => Ok(match text {
                word @ ("parallel" | "sequential") => Some(Value::Str(word.to_string())),
                _ => None,
            }),
            Rule::Workers => Ok(if off {
                None
            } else {
                Some(Value::Int(number(text)?))
            }),
            Rule::Words => Ok(if off {
                None
            } else {
                Some(Value::Seq(words(text)?))
            }),
            Rule::Word => Ok(if off {
                None
            } else {
                Some(Value::Str(text.to_string()))
            }),
        }
    }

    /// What the file has for the option, as it would be typed on a command
    /// line; `None` where it has nothing of it.
    pub fn shown(self, value: Option<&Value>) -> Option<String> {
        let value = value?;
        Some(match (self, value) {
            (Rule::Flag, Value::Bool(true)) => "on".to_string(),
            (Rule::Executor | Rule::Word, Value::Str(word)) => word.clone(),
            (Rule::Workers, Value::Int(number)) => number.to_string(),
            // A list is its words, as they are typed on a command line.
            (Rule::Words, Value::Seq(items)) => items
                .iter()
                .map(scalar)
                .collect::<Option<Vec<_>>>()
                .map_or_else(
                    || text(value),
                    |words| {
                        words
                            .iter()
                            .map(|word| quoted(word))
                            .collect::<Vec<_>>()
                            .join(" ")
                    },
                ),
            _ => text(value),
        })
    }
}

/// A scalar of the file as a word.
fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::Str(word) => Some(word.clone()),
        Value::Int(_) | Value::Float(_) | Value::Bool(_) => Some(text(value)),
        _ => None,
    }
}

/// A word as it is typed on a command line: as it is where nothing would
/// split it, in single quotes where a space or a quote is in it.
fn quoted(word: &str) -> String {
    let plain = !word.is_empty()
        && word.chars().all(|character| {
            character.is_ascii_alphanumeric() || "_./:=@%^+,-".contains(character)
        });
    if plain {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

/// The value as it stands on a line of the file, without its key.
fn text(value: &Value) -> String {
    Value::line("x", value)
        .strip_prefix("x: ")
        .unwrap_or_default()
        .to_string()
}

/// What the flags ask of the file: each option with the value to set it to,
/// or with `None` to take it out. Only what was given is in it.
pub(super) fn entries(settings: &ColconSettings) -> CliResult<Vec<(String, Option<Value>)>> {
    let mut wanted = Vec::new();
    for (given, name) in [
        (settings.symlink_install, "--symlink-install"),
        (settings.merge_install, "--merge-install"),
        (settings.continue_on_error, "--continue-on-error"),
    ] {
        if let Some(switch) = given {
            let typed = if switch == Switch::On { "on" } else { "off" };
            wanted.push((key(name), Rule::Flag.taken(typed)?));
        }
    }
    // What takes a word takes `off` as well, to be taken out.
    if let Some(executor) = settings.executor {
        let typed = match executor {
            Executor::Parallel => "parallel",
            Executor::Sequential => "sequential",
            Executor::Off => "off",
        };
        wanted.push((key("--executor"), Rule::Executor.taken(typed)?));
    }
    if let Some(workers) = &settings.parallel_workers {
        wanted.push((key("--parallel-workers"), Rule::Workers.taken(workers)?));
    }
    if let Some(arguments) = &settings.cmake_args {
        wanted.push((key("--cmake-args"), Rule::Words.taken(arguments)?));
    }
    if let Some(target) = &settings.cmake_target {
        wanted.push((key("--cmake-target"), Rule::Word.taken(target)?));
    }
    Ok(wanted)
}

/// A number of packages to build at once, as colcon takes it.
pub(in crate::cli) fn number(text: &str) -> CliResult<i64> {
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
pub(in crate::cli) fn words(line: &str) -> CliResult<Vec<Value>> {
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

    fn flag(value: Option<Switch>) -> ColconSettings {
        ColconSettings {
            symlink_install: value,
            ..ColconSettings::default()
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
        assert!(entries(&ColconSettings::default()).unwrap().is_empty());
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

    #[test]
    fn what_the_file_has_is_shown_as_it_would_be_typed() {
        assert_eq!(
            Some("on".to_string()),
            Rule::Flag.shown(Some(&Value::Bool(true)))
        );
        assert_eq!(None, Rule::Flag.shown(None));
        assert_eq!(
            Some("sequential".to_string()),
            Rule::Executor.shown(Some(&Value::Str("sequential".to_string())))
        );
        assert_eq!(
            Some("4".to_string()),
            Rule::Workers.shown(Some(&Value::Int(4)))
        );
        // The words of a list: bare where nothing would split them, in single
        // quotes where a space, a quote or nothing is in the word.
        let list = Value::Seq(vec![
            Value::Str("-DA=1".to_string()),
            Value::Str("-DB=2 3".to_string()),
            Value::Str("it's".to_string()),
            Value::Str(String::new()),
        ]);
        assert_eq!(
            Some("-DA=1 '-DB=2 3' 'it'\\''s' ''".to_string()),
            Rule::Words.shown(Some(&list))
        );
        // What is not the rule's own is the text of the file.
        assert_eq!(
            Some("\"a b\"".to_string()),
            Rule::Words.shown(Some(&Value::Str("a b".to_string())))
        );
    }
}
