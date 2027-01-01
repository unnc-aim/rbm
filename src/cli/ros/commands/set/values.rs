//! The values the three flags of `rbm set ros2` take: what each is checked
//! against before anything is written, and what Tab offers for it.
//!
//! A completer offers every value there is, whatever was typed. What fits is
//! decided for all candidates at once, in the completion engine, which is
//! also what keeps the options out of a place where a value belongs.

use std::ffi::OsStr;

use clap::builder::StyledStr;
use clap_complete::engine::{ArgValueCompleter, CompletionCandidate};

use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::yaml::Value;

/// The defaults of the three flags.
pub(super) const DEFAULTS: [(&str, &str); 3] = [
    ("ROS_DOMAIN_ID", "0"),
    ("RMW_IMPLEMENTATION", "rmw_cyclonedds_cpp"),
    ("ROS_LOCALHOST_ONLY", "1"),
];

/// Short names of the middleware ROS 2 ships with.
const RMW: [(&str, &str); 2] = [
    ("cyclonedds", "rmw_cyclonedds_cpp"),
    ("fastrtps", "rmw_fastrtps_cpp"),
];

/// The middleware identifier a name stands for.
pub(super) fn resolve_rmw(value: &str) -> CliResult<String> {
    if let Some((_, identifier)) = RMW.iter().find(|(name, _)| *name == value) {
        return Ok((*identifier).to_string());
    }
    if value.starts_with("rmw_") {
        return Ok(value.to_string());
    }
    let names = RMW
        .iter()
        .map(|(name, _)| *name)
        .collect::<Vec<_>>()
        .join(", ");
    Err(CliError::with_help(
        format!("unknown RMW implementation '{value}'"),
        format!("use one of: {names}, or an rmw_* identifier"),
    ))
}

/// A ROS domain id. Above 232 the participants of a domain no longer fit in
/// the ports.
pub(super) fn domain_id(value: &str) -> CliResult<String> {
    match value.parse::<u16>() {
        Ok(number @ 0..=232) => Ok(number.to_string()),
        _ => Err(CliError::failure(format!(
            "'{value}' is not a ROS domain id: a number from 0 to 232"
        ))),
    }
}

/// ROS_LOCALHOST_ONLY, 0 or 1.
pub(super) fn localhost_only(value: &str) -> CliResult<String> {
    match value {
        "0" | "1" => Ok(value.to_string()),
        _ => Err(CliError::failure(format!(
            "'{value}' is not ROS_LOCALHOST_ONLY: 0 or 1"
        ))),
    }
}

/// What Tab offers for `--rmw`: the short names, each with the
/// implementation it stands for, then the start of the name of any other one.
pub fn rmw_completer() -> ArgValueCompleter {
    offered(|| {
        let in_shell = std::env::var("RMW_IMPLEMENTATION").ok();
        RMW.iter()
            .map(|(name, identifier)| {
                candidate(name, identifier, in_shell.as_deref() == Some(*identifier))
            })
            .chain([candidate(
                "rmw_",
                "any implementation by its rmw_* name",
                false,
            )])
            .collect()
    })
}

/// What Tab offers for `--domain-id`: the default, and the domain of this
/// shell when it is another one.
pub fn domain_id_completer() -> ArgValueCompleter {
    offered(|| {
        let in_shell = std::env::var("ROS_DOMAIN_ID")
            .ok()
            .and_then(|value| domain_id(&value).ok());
        let mut candidates = vec![candidate(
            "0",
            "the default",
            in_shell.as_deref() == Some("0"),
        )];
        if let Some(value) = in_shell.filter(|value| value != "0") {
            candidates.push(candidate(&value, "as in this shell", false));
        }
        candidates
    })
}

/// What Tab offers for `--localhost-only`.
pub fn localhost_only_completer() -> ArgValueCompleter {
    offered(|| {
        let in_shell = std::env::var("ROS_LOCALHOST_ONLY").ok();
        [("0", "the network too"), ("1", "this machine only")]
            .into_iter()
            .map(|(value, told)| candidate(value, told, in_shell.as_deref() == Some(value)))
            .collect()
    })
}

/// A value with what tells it apart, and the remark that the file has it.
pub(super) fn in_the_file(value: &str, told: &str, now: bool) -> CompletionCandidate {
    let help = if now {
        format!("{told}, as in the file")
    } else {
        told.to_string()
    };
    CompletionCandidate::new(value).help(Some(StyledStr::from(help)))
}

/// A word as it is typed on a command line: as it is where nothing would
/// split it, in single quotes where a space or a quote is in it.
pub(super) fn quoted(word: &str) -> String {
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

/// A list of a file as its words are typed on a command line; `None` where
/// the value is no list of scalars.
pub(super) fn as_typed(value: &Value) -> Option<String> {
    let Value::Seq(items) = value else {
        return None;
    };
    let words = items
        .iter()
        .map(|item| match item {
            Value::Str(word) => Some(word.clone()),
            Value::Int(_) | Value::Float(_) | Value::Bool(_) | Value::Null => Some(item.shown()),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    Some(
        words
            .iter()
            .map(|word| quoted(word))
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// A completer that offers its candidates whatever was typed.
pub(super) fn offered(
    candidates: impl Fn() -> Vec<CompletionCandidate> + Send + Sync + 'static,
) -> ArgValueCompleter {
    ArgValueCompleter::new(move |_: &OsStr| candidates())
}

/// A value with what tells it apart, and the remark that this shell has it.
fn candidate(value: &str, told: &str, in_shell: bool) -> CompletionCandidate {
    let help = if in_shell {
        format!("{told}, as in this shell")
    } else {
        told.to_string()
    };
    CompletionCandidate::new(value).help(Some(StyledStr::from(help)))
}
