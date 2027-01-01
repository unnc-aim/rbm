//! The flags of `rbm set colcon`: what Tab offers for each, what goes into
//! the file of colcon for it, and how what the file has is shown, as the
//! flags would be typed to write it.
//!
//! A completer offers every value there is, whatever was typed. What fits is
//! decided for all candidates at once, in the completion engine, as for the
//! flags of `rbm set ros2`. A value says when the file has the option set already.

use std::ffi::OsStr;

use clap::builder::StyledStr;
use clap_complete::engine::{ArgValueCompleter, CompletionCandidate};
use indexmap::IndexMap;

use super::super::values::{as_typed, in_the_file, offered};
use crate::cli::args::{ColconSettings, Executor, Switch};
use crate::cli::completions::current_account;
use crate::cli::completions::engine::values::{before, line, selected};
use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::colcon::defaults::{self, key};
use crate::cli::ros::colcon::options::{self, HANDLERS, Setting, Takes};
use crate::cli::ros::colcon::sources;
use crate::cli::ros::yaml::Value;

/// The options of `colcon build` with a flag of their own in `rbm set colcon`
/// and a row on the panel, each with what it takes. Every other option goes
/// through `--option`.
pub(in crate::cli) const FLAGS: [(&str, Rule); 8] = [
    ("--symlink-install", Rule::Flag),
    ("--merge-install", Rule::Flag),
    ("--continue-on-error", Rule::Flag),
    ("--executor", Rule::OneOf(&["parallel", "sequential"])),
    ("--parallel-workers", Rule::Workers),
    ("--event-handlers", Rule::Handlers),
    ("--cmake-args", Rule::Words),
    ("--cmake-target", Rule::Word),
];

/// What an option of `colcon build` takes, and how the file tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::cli) enum Rule {
    /// A flag: a default when it is in the file, and no default when it is
    /// not, as `false` would only be what colcon starts with.
    Flag,
    /// One of a few words: `parallel` or `sequential`, as `--executor` takes.
    OneOf(&'static [&'static str]),
    /// A number of packages built at once.
    Workers,
    /// The event handlers of colcon, each with `+` or `-` at its end.
    Handlers,
    /// A line of arguments, as the words of it.
    Words,
    /// A word.
    Word,
}

impl From<Takes> for Rule {
    fn from(takes: Takes) -> Self {
        match takes {
            Takes::Nothing => Rule::Flag,
            Takes::OneOf(words) => Rule::OneOf(words),
            Takes::Number => Rule::Workers,
            Takes::Word => Rule::Word,
            // Packages and patterns are words as well; colcon tells a name it
            // does not know.
            Takes::Packages | Takes::Words => Rule::Words,
            Takes::Handlers => Rule::Handlers,
        }
    }
}

impl Rule {
    /// What the file gets for what was typed: `None` takes the option out,
    /// as `off` does.
    pub fn taken(self, text: &str) -> CliResult<Option<Value>> {
        let off = text.eq_ignore_ascii_case("off");
        match self {
            Rule::Flag => Ok(match text {
                "on" => Some(Value::Bool(true)),
                _ if off => None,
                other => return Err(CliError::failure(format!("'{other}' is not on or off"))),
            }),
            Rule::OneOf(words) => Ok(match words.iter().find(|word| **word == text) {
                Some(word) => Some(Value::Str((*word).to_string())),
                _ if off => None,
                _ => {
                    return Err(CliError::failure(format!(
                        "'{text}' is not one of: {}, or off",
                        words.join(", ")
                    )));
                }
            }),
            Rule::Workers => Ok(if off {
                None
            } else {
                Some(Value::Int(number(text)?))
            }),
            Rule::Handlers => Ok(if off {
                None
            } else {
                Some(known(&strings(words(text)?))?)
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
            // What colcon starts with is what the file says when it says nothing.
            (Rule::Flag, Value::Bool(false)) => "off".to_string(),
            (Rule::OneOf(_) | Rule::Word, Value::Str(word)) => word.clone(),
            (Rule::Workers, Value::Int(number)) => number.to_string(),
            // A list is its words, as they are typed on a command line.
            (Rule::Handlers | Rule::Words, _) => as_typed(value).unwrap_or_else(|| value.shown()),
            _ => value.shown(),
        })
    }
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
        wanted.push((
            key("--executor"),
            Rule::OneOf(&["parallel", "sequential"]).taken(typed)?,
        ));
    }
    if let Some(workers) = &settings.parallel_workers {
        wanted.push((key("--parallel-workers"), Rule::Workers.taken(workers)?));
    }
    // The event handlers, as many as named: `off` alone takes the option out.
    if settings
        .event_handlers
        .first()
        .is_some_and(|only| only.eq_ignore_ascii_case("off"))
    {
        wanted.push((key("--event-handlers"), None));
    } else if !settings.event_handlers.is_empty() {
        wanted.push((
            key("--event-handlers"),
            Some(known(&settings.event_handlers)?),
        ));
    }
    if let Some(arguments) = &settings.cmake_args {
        wanted.push((key("--cmake-args"), Rule::Words.taken(arguments)?));
    }
    if let Some(target) = &settings.cmake_target {
        wanted.push((key("--cmake-target"), Rule::Word.taken(target)?));
    }
    // Each pair of `--option`: the name of an option, then what it takes.
    for pair in settings.option.chunks(2) {
        wanted.push((key(&pair[0]), taken(&pair[0], &pair[1])?));
    }
    Ok(wanted)
}

/// What `--option` asks of the file: the value in the shape colcon reads for
/// that option, as it refuses any other.
fn taken(name: &str, value: &str) -> CliResult<Option<Value>> {
    let Some(setting) = options::named(name) else {
        return Err(CliError::with_help(
            format!("'{name}' is not an option of `colcon build` that rbm knows"),
            "Tab after `--option` offers the ones it does".to_string(),
        ));
    };
    Rule::from(setting.takes).taken(value)
}

/// The words of a list as they were typed.
fn strings(items: Vec<Value>) -> Vec<String> {
    items
        .into_iter()
        .map(|item| match item {
            Value::Str(word) => word,
            _ => item.shown(),
        })
        .collect()
}

/// The event handlers as the file has them, each one colcon knows by name.
fn known(named: &[String]) -> CliResult<Value> {
    for word in named {
        if options::handler(word).is_none() {
            return Err(not_a_handler(word));
        }
    }
    Ok(Value::Seq(
        named.iter().map(|word| Value::Str(word.clone())).collect(),
    ))
}

fn not_a_handler(word: &str) -> CliError {
    let names = HANDLERS
        .iter()
        .map(|(name, _, _)| *name)
        .collect::<Vec<_>>()
        .join(", ");
    CliError::failure(format!(
        "'{word}' is not an event handler of colcon: one of {names}, with + or - at its end"
    ))
}

/// What the file has for `option`, as `rbm set colcon` would be typed to
/// write it: `--symlink-install`, `--cmake-args -DA=1`, or, for an option
/// with no flag of its own, `--option cmake-clean-cache on`.
pub(in crate::cli) fn typed(option: &str, value: &Value) -> String {
    let flag = FLAGS.iter().find(|(flag, _)| key(flag) == option);
    let rule = flag
        .map(|(_, rule)| *rule)
        .or_else(|| options::named(option).map(|setting| Rule::from(setting.takes)));
    let Some(rule) = rule else {
        return format!("--option {option} {}", value.shown());
    };
    // A flag of its own stands alone when on.
    let shown = match (flag.is_some(), rule, value) {
        (true, Rule::Flag, Value::Bool(true)) => return format!("--{option}"),
        _ => rule.shown(Some(value)).unwrap_or_else(|| value.shown()),
    };
    if flag.is_some() {
        format!("--{option} {shown}")
    } else {
        format!("--option {option} {shown}")
    }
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

/// A line of arguments as the words of it, split as a shell would.
pub(in crate::cli) fn words(line: &str) -> CliResult<Vec<Value>> {
    shlex::split(line)
        .map(|words| words.into_iter().map(Value::Str).collect())
        .ok_or_else(|| {
            CliError::failure(format!(
                "'{line}' does not read as arguments: a quote is not closed"
            ))
        })
}

/// What Tab offers for a flag: on, and off to take it out of the file again.
pub fn switch_completer(option: &'static str) -> ArgValueCompleter {
    offered(|| {
        vec![
            candidate("on", "make it the default", set_in_file(option)),
            candidate("off", "take it out of the file", false),
        ]
    })
}

/// What Tab offers for `--executor`: the two of colcon, then off.
pub fn executor_completer() -> ArgValueCompleter {
    offered(executor_values)
}

fn executor_values() -> Vec<CompletionCandidate> {
    let now = in_file(&key("--executor")).and_then(|value| match value {
        Value::Str(word) => Some(word),
        _ => None,
    });
    vec![
        candidate(
            "parallel",
            "the default of colcon: every package that can be built at once",
            now.as_deref() == Some("parallel"),
        ),
        candidate(
            "sequential",
            "one package at a time",
            now.as_deref() == Some("sequential"),
        ),
        off(),
    ]
}

/// What Tab offers for `--parallel-workers`: as many as this machine has
/// cores, no limit, or off.
pub fn parallel_workers_completer() -> ArgValueCompleter {
    offered(number_values)
}

fn number_values() -> Vec<CompletionCandidate> {
    let cores = std::thread::available_parallelism().map_or(0, |cores| cores.get());
    vec![
        candidate(
            &cores.to_string(),
            "one worker per core of this machine",
            false,
        ),
        candidate("0", "no limit", false),
        off(),
    ]
}

/// What Tab offers for `--event-handlers`: each handler of colcon to switch
/// on and to switch off, those in the file said to be there.
pub fn handlers_completer() -> ArgValueCompleter {
    offered(handler_values)
}

fn handler_values() -> Vec<CompletionCandidate> {
    let in_file = in_file(&key("--event-handlers"))
        .and_then(|value| match value {
            Value::Seq(words) => Some(words),
            _ => None,
        })
        .unwrap_or_default();
    HANDLERS
        .iter()
        .flat_map(|(name, told, _)| {
            let there = |sign: char| {
                in_file.iter().any(
                    |item| matches!(item, Value::Str(word) if word == &format!("{name}{sign}")),
                )
            };
            [
                candidate(&format!("{name}+"), &format!("on: {told}"), there('+')),
                candidate(&format!("{name}-"), &format!("off: {told}"), there('-')),
            ]
        })
        .collect()
}

/// What Tab offers for `--option`: the options of `colcon build` by the name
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
            let file = file();
            return options::BUILD
                .iter()
                .map(|setting| {
                    let mut help = StyledStr::from(setting.help);
                    if file
                        .as_ref()
                        .is_some_and(|file| file.contains_key(key(setting.name).as_str()))
                    {
                        help.push_str(", as in the file");
                    }
                    CompletionCandidate::new(setting.name.trim_start_matches('-')).help(Some(help))
                })
                .collect();
        };
        options::named(name).map_or_else(Vec::new, offered_by)
    })
}

/// What an option takes after `--option`: what its flag offers, and off to
/// take it out of the file.
fn offered_by(setting: &Setting) -> Vec<CompletionCandidate> {
    let now = in_file(&key(setting.name));
    match setting.takes {
        Takes::Handlers => handler_values(),
        Takes::Number => number_values(),
        Takes::OneOf(_) if setting.name == "--executor" => executor_values(),
        Takes::OneOf(words) => words
            .iter()
            .map(|item| {
                candidate(
                    item,
                    "as colcon takes it",
                    matches!(&now, Some(Value::Str(word)) if word == item),
                )
            })
            .chain([off()])
            .collect(),
        Takes::Nothing => vec![
            candidate(
                "on",
                "make it the default",
                matches!(now, Some(Value::Bool(true))),
            ),
            off(),
        ],
        // The packages of the workspace the line selects; nothing is said of
        // what went wrong, as a completion offers candidates only.
        Takes::Packages => {
            let mut candidates: Vec<CompletionCandidate> = selected(&line())
                .map(|workspace| sources::packages(&workspace.directory))
                .unwrap_or_default()
                .into_iter()
                .map(CompletionCandidate::new)
                .collect();
            candidates.push(off());
            candidates
        }
        Takes::Word | Takes::Words => vec![off()],
    }
}

/// What Tab offers for what takes anything: off, to take it out of the file.
pub fn off_completer() -> ArgValueCompleter {
    offered(|| vec![off()])
}

/// The option as the file has it now: the file colcon reads in this shell,
/// read as colcon reads it.
fn in_file(option: &str) -> Option<Value> {
    file()?.get(option).cloned()
}

/// The `build` block of the file colcon reads in this shell, read as colcon
/// reads it.
fn file() -> Option<IndexMap<String, Value>> {
    let home = current_account().ok()?.home;
    let text = std::fs::read_to_string(defaults::read_from(&home)).ok()?;
    Value::parse(&text).ok()?.build().cloned()
}

fn set_in_file(option: &str) -> bool {
    matches!(in_file(option), Some(Value::Bool(true)))
}

fn candidate(value: &str, told: &str, now: bool) -> CompletionCandidate {
    in_the_file(value, told, now)
}

fn off() -> CompletionCandidate {
    in_the_file("off", "take it out of the file", false)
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

    fn word(value: &str) -> Value {
        Value::Str(value.to_string())
    }

    fn words(values: &[&str]) -> Value {
        Value::Seq(values.iter().map(|value| word(value)).collect())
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
        settings.event_handlers = vec!["console_direct+".to_string(), "summary-".to_string()];
        settings.cmake_args = Some("-DA=1 \"-DB=2 3\"".to_string());
        settings.cmake_target = Some("install".to_string());
        assert_eq!(
            vec![
                ("executor".to_string(), Some(word("sequential"))),
                ("parallel-workers".to_string(), Some(Value::Int(4))),
                (
                    "event-handlers".to_string(),
                    Some(words(&["console_direct+", "summary-"]))
                ),
                ("cmake-args".to_string(), Some(words(&["-DA=1", "-DB=2 3"]))),
                ("cmake-target".to_string(), Some(word("install"))),
            ],
            entries(&settings).unwrap()
        );

        let mut settings = flag(None);
        settings.executor = Some(Executor::Off);
        settings.parallel_workers = Some("off".to_string());
        settings.event_handlers = vec!["off".to_string()];
        settings.cmake_args = Some("off".to_string());
        settings.cmake_target = Some("off".to_string());
        assert_eq!(
            vec![
                off("executor"),
                off("parallel-workers"),
                off("event-handlers"),
                off("cmake-args"),
                off("cmake-target")
            ],
            entries(&settings).unwrap()
        );
    }

    #[test]
    fn every_option_of_colcon_build_goes_in_by_its_name() {
        // A flag, a word, a number, a list and the packages, in the shape the
        // file reads them in; the dashes in front of the name are optional.
        let mut settings = flag(None);
        settings.option = [
            "cmake-clean-cache",
            "on",
            "--build-base",
            "/tmp/build",
            "cmake-force-configure",
            "off",
            "--executor",
            "sequential",
            "event-handlers",
            "console_cohesion- console_direct+",
            "packages-select",
            "demo_nodes_py",
            "mixin",
            "rel-with-deb-info",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            vec![
                ("cmake-clean-cache".to_string(), Some(Value::Bool(true))),
                ("build-base".to_string(), Some(word("/tmp/build"))),
                off("cmake-force-configure"),
                ("executor".to_string(), Some(word("sequential"))),
                (
                    "event-handlers".to_string(),
                    Some(words(&["console_cohesion-", "console_direct+"]))
                ),
                (
                    "packages-select".to_string(),
                    Some(words(&["demo_nodes_py"]))
                ),
                ("mixin".to_string(), Some(words(&["rel-with-deb-info"]))),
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

        // An option rbm does not know, a value in the wrong shape for one it
        // does, and an event handler colcon does not have.
        for (name, value, said) in [
            ("no-such-option", "on", "not an option of `colcon build`"),
            ("cmake-clean-cache", "maybe", "is not on or off"),
            (
                "executor",
                "together",
                "is not one of: parallel, sequential, or off",
            ),
            (
                "event-handlers",
                "console_std+",
                "is not an event handler of colcon",
            ),
        ] {
            let mut settings = flag(None);
            settings.option = vec![name.to_string(), value.to_string()];
            let error = entries(&settings).unwrap_err();
            assert!(error.message().contains(said), "{}", error.message());
        }

        let mut settings = flag(None);
        settings.event_handlers = vec!["console_std+".to_string()];
        let error = entries(&settings).unwrap_err();
        assert!(error.message().contains("is not an event handler"));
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
            Rule::OneOf(&["parallel", "sequential"]).shown(Some(&word("sequential")))
        );
        assert_eq!(
            Some("4".to_string()),
            Rule::Workers.shown(Some(&Value::Int(4)))
        );
        // The words of a list: bare where nothing would split them, in single
        // quotes where a space, a quote or nothing is in the word.
        let list = words(&["-DA=1", "-DB=2 3", "it's", ""]);
        assert_eq!(
            Some("-DA=1 '-DB=2 3' 'it'\\''s' ''".to_string()),
            Rule::Words.shown(Some(&list))
        );
        // What is not the rule's own is the text of the file.
        assert_eq!(
            Some("\"a b\"".to_string()),
            Rule::Words.shown(Some(&word("a b")))
        );
    }

    #[test]
    fn the_file_is_shown_as_it_would_be_typed() {
        // With the flag of its own where there is one, with `--option` for
        // every other option, and as the file has it for what rbm does not know.
        for (option, value, shown) in [
            ("symlink-install", Value::Bool(true), "--symlink-install"),
            (
                "symlink-install",
                Value::Bool(false),
                "--symlink-install off",
            ),
            ("executor", word("sequential"), "--executor sequential"),
            ("parallel-workers", Value::Int(4), "--parallel-workers 4"),
            (
                "event-handlers",
                words(&["console_direct+", "console_cohesion-"]),
                "--event-handlers console_direct+ console_cohesion-",
            ),
            (
                "cmake-args",
                words(&["-DA=1", "-DB=2"]),
                "--cmake-args -DA=1 -DB=2",
            ),
            ("cmake-target", word("install"), "--cmake-target install"),
            (
                "cmake-clean-cache",
                Value::Bool(true),
                "--option cmake-clean-cache on",
            ),
            (
                "cmake-clean-cache",
                Value::Bool(false),
                "--option cmake-clean-cache off",
            ),
            (
                "build-base",
                word("/tmp/build"),
                "--option build-base /tmp/build",
            ),
            (
                "packages-select",
                words(&["a", "b"]),
                "--option packages-select a b",
            ),
            ("what-else", word("x"), "--option what-else x"),
        ] {
            assert_eq!(shown, typed(option, &value), "{option}");
        }
    }
}
