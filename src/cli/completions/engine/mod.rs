//! Answering a completion request: the candidates for the last word of the
//! command line, best match first.

pub(crate) mod matching;
pub(super) mod scripts;
pub(crate) mod values;

use std::io::Write;

use clap_complete::env::Shells;

use crate::cli::args;

use scripts::{COMPLETE_ENV_VAR, registration};

/// Serve shell completion requests (`RBM_COMPLETE=<shell> rbm -- <words>`).
///
/// Runs before normal argument parsing; when the variable is set the request is
/// answered on stdout and the process exits.
pub fn handle_complete_env() {
    let Some(shell) = std::env::var_os(COMPLETE_ENV_VAR) else {
        return;
    };
    if shell.is_empty() || shell == "0" {
        return;
    }
    // SAFETY: this runs once at start-up, before anything could start a thread.
    unsafe { std::env::remove_var(COMPLETE_ENV_VAR) };
    if let Err(error) = complete(&shell.to_string_lossy()) {
        error.exit();
    }
    std::process::exit(0);
}

/// The config file completer, for `--config`.
pub fn config_file_completer() -> clap_complete::engine::ArgValueCompleter {
    values::config_file_completer()
}

/// The directory completer, for `--root`.
pub fn directory_completer() -> clap_complete::engine::ArgValueCompleter {
    values::directory_completer()
}

/// Whether a candidate is the value of an argument, rather than an option or
/// a command: clap lists those under the heading they are shown in, and tags
/// a value with the argument it belongs to.
fn is_value(candidate: &clap_complete::engine::CompletionCandidate) -> bool {
    candidate
        .get_tag()
        .is_some_and(|tag| !matches!(tag.to_string().as_str(), "Options" | "Commands"))
}

/// Whether a candidate is an option of the command, as clap tags the ones it
/// lists under its heading.
fn is_option(candidate: &clap_complete::engine::CompletionCandidate) -> bool {
    candidate
        .get_tag()
        .is_some_and(|tag| tag.to_string() == "Options")
}

/// The options in blocks, each of them in the order of the help page: what
/// the command sets first, on its own, then its switches and the file it acts
/// on, then what every command takes, and help last. Everything else stays
/// where it is, and so do the places of the options among it.
fn blocks(candidates: &mut Vec<clap_complete::engine::CompletionCandidate>) {
    let mut places: Vec<Option<clap_complete::engine::CompletionCandidate>> =
        candidates.drain(..).map(Some).collect();
    let mut options = Vec::new();
    for place in &mut places {
        match place.take() {
            Some(candidate) if !is_option(&candidate) => *place = Some(candidate),
            Some(candidate) => options.push(candidate),
            None => {}
        }
    }
    // A stable sort: within a block the order of the help page stands.
    options.sort_by_key(block);
    for (place, candidate) in places
        .iter_mut()
        .filter(|place| place.is_none())
        .zip(options)
    {
        *place = Some(candidate);
    }
    candidates.extend(places.into_iter().flatten());
}

/// The block an option is offered in, as its help page places it.
fn block(candidate: &clap_complete::engine::CompletionCandidate) -> args::Block {
    let id = candidate
        .get_id()
        .and_then(|id| id.strip_prefix("arg::"))
        .unwrap_or_default();
    args::block(id, candidate.get_display_order().unwrap_or(usize::MAX))
}

/// A candidate on its way to a shell, with the help that was attached to it.
struct Shown {
    value: String,
    help: Option<String>,
}

impl From<clap_complete::engine::CompletionCandidate> for Shown {
    fn from(candidate: clap_complete::engine::CompletionCandidate) -> Self {
        Shown {
            value: candidate.get_value().to_string_lossy().into_owned(),
            help: candidate.get_help().map(|help| {
                help.to_string()
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_string()
            }),
        }
    }
}

impl AsRef<str> for Shown {
    fn as_ref(&self) -> &str {
        &self.value
    }
}

/// Answer one request: the candidates for the last word of the command line,
/// best match first.
fn complete(shell: &str) -> clap::error::Result<()> {
    // The words of the command line follow `--`; before it come rbm's own arguments.
    let mut arguments: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    match arguments.iter().position(|argument| argument == "--") {
        Some(position) => {
            arguments.drain(..=position);
        }
        None => arguments.clear(),
    }
    let current_dir = std::env::current_dir().ok();
    let mut command = args::command();
    command.build();

    if arguments.is_empty() {
        // No word to complete: the shell asks for the registration script.
        let script = registration(shell).unwrap_or_default();
        return std::io::stdout()
            .write(script.as_bytes())
            .map(|_| ())
            .map_err(io_error);
    }

    // bash names the word being completed; the other scripts leave it to
    // the last one, which it always is.
    let mut index = std::env::var("_CLAP_COMPLETE_INDEX")
        .ok()
        .and_then(|index| index.parse().ok())
        .unwrap_or(arguments.len() - 1);
    // bash breaks `--rmw=cyclonedds` at the `=`, and names the value alone as
    // the word being completed.
    let attached = (shell == "bash")
        .then(|| rejoin(&mut arguments, &mut index))
        .flatten();

    let typed = arguments
        .last()
        .map(|argument| argument.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !matches!(shell, "bash" | "zsh" | "fish") {
        // A shell rbm ships no registration script of its own for: clap's own
        // completer for it answers, in clap's own order.
        let shells = Shells::builtins();
        let Some(completer) = shells.completer(shell) else {
            return Ok(());
        };
        let mut buffer = Vec::new();
        completer
            .write_complete(&mut command, arguments, current_dir.as_deref(), &mut buffer)
            .map_err(io_error)?;
        return std::io::stdout()
            .write(&buffer)
            .map(|_| ())
            .map_err(io_error);
    }

    // After the `--` of `rbm build` everything goes to the build tool, and clap
    // cannot tell the services from its options there: the word is answered from
    // what colcon, or catkin where it keeps the workspace, takes.
    let candidates = match values::to_build_tool(&arguments) {
        Some(candidates) => candidates,
        None => {
            clap_complete::engine::complete(&mut command, arguments, index, current_dir.as_deref())?
        }
    };
    // Where a value belongs, as after `rbm start` or after `--rmw`, only values
    // are offered, known before the matching by what they are tagged with: the
    // services and nothing else, and what `--rmw` takes, whatever was typed.
    // An option started by hand is completed as one; and where no value
    // belongs, options stand beside the subcommands, as Cargo lists them, in
    // the blocks of their help page.
    let mut candidates = candidates;
    blocks(&mut candidates);
    if candidates.iter().any(is_value) && !typed.starts_with('-') {
        candidates.retain(is_value);
    }
    let mut shown = matching::ranked(candidates.into_iter().map(Shown::from), &typed);
    if let Some(prefix) = attached {
        // The value is what bash puts after the `=`: the option stays as typed.
        shown.retain(|candidate| candidate.value.starts_with(&prefix));
        for candidate in &mut shown {
            candidate.value.replace_range(..prefix.len(), "");
        }
    }

    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    match shell {
        // bash splits on the separator it passed along.
        "bash" => {
            let separator = std::env::var("_CLAP_IFS")
                .ok()
                .and_then(|ifs| ifs.parse::<String>().ok())
                .unwrap_or_else(|| "\n".to_string());
            for (index, candidate) in shown.iter().enumerate() {
                if index != 0 {
                    write!(out, "{separator}")?;
                }
                write!(out, "{}", candidate.value)?;
            }
        }
        // zsh and fish take one candidate per line, followed by its help.
        _ => {
            for candidate in &shown {
                write!(out, "{}", candidate.value)?;
                if let Some(help) = &candidate.help {
                    write!(out, "\t{help}")?;
                }
                writeln!(out)?;
            }
        }
    }
    Ok(())
}

/// Put an option and its value back together, as bash hands them to rbm: its
/// completion breaks `--rmw=cy` at the `=` and sends `--rmw`, `=` and `cy` as
/// three words, the last of them the one being completed. clap wants the word
/// whole, so the three become one at `index`, which moves to it. What is
/// returned is the part before the value, `--rmw=`: clap answers whole words,
/// and bash replaces the value alone.
fn rejoin(arguments: &mut Vec<std::ffi::OsString>, index: &mut usize) -> Option<String> {
    let option = arguments.get(index.checked_sub(2)?)?;
    let equals = arguments.get(*index - 1)?;
    let value = arguments.get(*index)?;
    let option = option.to_string_lossy();
    if equals != "=" || !option.starts_with('-') {
        return None;
    }
    let prefix = format!("{option}=");
    let mut whole = std::ffi::OsString::from(prefix.clone());
    whole.push(value);
    arguments.drain(*index - 2..=*index);
    arguments.insert(*index - 2, whole);
    *index -= 2;
    Some(prefix)
}

fn io_error(error: std::io::Error) -> clap::error::Error {
    clap::Error::raw(clap::error::ErrorKind::Io, error.to_string())
}
