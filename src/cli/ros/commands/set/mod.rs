//! The ROS 2 DDS environment written into the files a shell reads: by
//! [`panel`], which asks for it with everything else a shell needs, and by
//! `rbm set ros2`, which takes it as flags.
//!
//! Only the variables asked for are written. A flag given without a value, or
//! no flag at all, takes its default after a confirmation, as the earlier tool
//! did. An assignment that a file already has is changed where it is; the
//! rest goes into one block of rbm's at the end of the file, and a variable
//! without a value is taken out of both. What a value may be, and what Tab
//! offers for it, is in [`values`]. The shell completion is written for a user
//! by `rbm set completion`, which lives in
//! [`crate::cli::completions`]; the defaults of colcon by `rbm set colcon`,
//! which is [`colcon`], and of catkin for one workspace by `rbm set catkin`,
//! which is [`catkin`]; and systemd in WSL by `rbm set wsl`, which is [`wsl`].

// The completion engine attaches the completers to the flags of the command.
pub(in crate::cli) mod catkin;
pub(in crate::cli) mod colcon;
pub(in crate::cli) mod panel;
pub(in crate::cli) mod values;
pub(in crate::cli) mod wsl;

use std::path::PathBuf;

use crate::cli::args::{CompletionShell, Given, Options};
use crate::cli::completions::{Account, Environment, current_account, fish_config_file};
use crate::cli::error::{CliError, CliResult};
use crate::cli::root::{self, is_root};
use crate::cli::ros::terminal::prompt::Prompts;
use crate::cli::shell::Shell;
use values::{DEFAULTS, domain_id, localhost_only, resolve_rmw};

/// The block rbm keeps in a startup file.
const BEGIN: &str = "# >>> rbm ROS environment >>>";
const END: &str = "# <<< rbm ROS environment <<<";

/// How a file spells an environment variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Syntax {
    /// `export KEY=value`, as bash and zsh read it.
    Shell,
    /// `KEY=value`, as `pam_env` reads `/etc/environment`.
    Environment,
    /// `set -gx KEY value`, as fish reads it.
    Fish,
}

impl Syntax {
    fn line(self, key: &str, value: &str) -> String {
        let quoted = if value.is_empty()
            || value
                .chars()
                .any(|character| " \t\"'\\$".contains(character))
        {
            format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
        } else {
            value.to_string()
        };
        match self {
            Syntax::Shell => format!("export {key}={quoted}"),
            Syntax::Environment => format!("{key}={quoted}"),
            Syntax::Fish => format!("set -gx {key} {quoted}"),
        }
    }

    /// The value a line gives a variable, read as a shell reads the line:
    /// `None` where the line assigns something else, or nothing.
    fn value(self, line: &str, key: &str) -> Option<String> {
        if self.variable(line) != Some(key) {
            return None;
        }
        let line = line.trim_start();
        Some(match self {
            // Spaces around the `=` are allowed, as in writing.
            Syntax::Shell | Syntax::Environment => unquoted(line.split_once('=')?.1),
            // `set -gx KEY value`: the word after the key, quoted as fish
            // reads it.
            Syntax::Fish => shlex::split(line)?
                .into_iter()
                .skip_while(|word| word != key)
                .nth(1)?,
        })
    }

    /// The variable a line assigns, when it assigns one.
    fn variable(self, line: &str) -> Option<&str> {
        let line = line.trim_start();
        match self {
            Syntax::Shell | Syntax::Environment => {
                let line = line.strip_prefix("export ").unwrap_or(line);
                let (key, _) = line.split_once('=')?;
                // Spaces around the `=` are allowed.
                (is_variable_name(key.trim()) && !key.trim_start().starts_with('#'))
                    .then(|| key.trim())
            }
            Syntax::Fish => {
                let rest = line.strip_prefix("set ")?;
                let mut words = rest.split_whitespace().peekable();
                while words.peek().is_some_and(|word| word.starts_with('-')) {
                    words.next();
                }
                let key = words.next()?;
                is_variable_name(key).then_some(key)
            }
        }
    }
}

/// The value in what follows the `=` of an assignment, as a shell reads it:
/// in double quotes, with what a backslash escapes as it is, in single quotes,
/// or a bare word up to the next space.
fn unquoted(text: &str) -> String {
    let text = text.trim_start();
    let mut characters = text.chars();
    match characters.next() {
        Some('"') => {
            let mut value = String::new();
            let mut escaped = false;
            for character in characters {
                if escaped {
                    value.push(character);
                    escaped = false;
                } else {
                    match character {
                        '\\' => escaped = true,
                        '"' => break,
                        character => value.push(character),
                    }
                }
            }
            value
        }
        Some('\'') => characters
            .take_while(|character| *character != '\'')
            .collect(),
        _ => text
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_string(),
    }
}

/// Whether `text` looks like a variable name.
fn is_variable_name(text: &str) -> bool {
    let mut characters = text.chars();
    characters
        .next()
        .is_some_and(|character| character.is_ascii_alphabetic() || character == '_')
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// One setting changed, added or taken out in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// Whether the line is new in that file.
    pub added: bool,
    /// As it is written; of a setting taken out, as the file had it.
    pub line: String,
    /// The setting was taken out of the file.
    pub removed: bool,
}

/// `text` with every variable of `assignments` set, in the spelling of
/// `syntax`, and what was changed.
///
/// An assignment the file already has is changed where it is. What it lacks
/// goes into the block of rbm's, which also gives up a variable the file
/// assigns elsewhere now: one place per variable, as a shell would have it. A
/// variable without a value is taken out, from wherever the file has it.
pub fn updated(
    text: &str,
    assignments: &[(String, Option<String>)],
    syntax: Syntax,
) -> (String, Vec<Change>) {
    let (outside, block) = split_block(text);
    let mut changes = Vec::new();
    let asked = |key: &str| assignments.iter().find(|(asked, _)| asked == key);

    let mut lines: Vec<String> = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for line in outside.lines() {
        match syntax.variable(line).and_then(asked) {
            Some((_, None)) => changes.push(Change {
                added: false,
                line: line.trim_start().to_string(),
                removed: true,
            }),
            Some((key, Some(value))) => {
                let fresh = syntax.line(key, value);
                if fresh != line {
                    changes.push(Change {
                        added: false,
                        line: fresh.clone(),
                        removed: false,
                    });
                }
                seen.push(key);
                lines.push(fresh);
            }
            None => lines.push(line.to_string()),
        }
    }

    let mut kept: Vec<String> = Vec::new();
    for line in block.lines() {
        match syntax.variable(line).and_then(asked) {
            Some((_, None)) => changes.push(Change {
                added: true,
                line: line.to_string(),
                removed: true,
            }),
            // Assigned elsewhere in the file now: the block lets it go.
            Some((key, _)) if seen.contains(&key.as_str()) => {}
            Some((key, Some(value))) => {
                let fresh = syntax.line(key, value);
                if fresh != line {
                    changes.push(Change {
                        added: true,
                        line: fresh.clone(),
                        removed: false,
                    });
                }
                kept.push(fresh);
            }
            None => kept.push(line.to_string()),
        }
    }
    for (key, value) in assignments {
        let Some(value) = value else {
            continue;
        };
        let held = block
            .lines()
            .any(|line| syntax.variable(line) == Some(key.as_str()));
        if !seen.contains(&key.as_str()) && !held {
            let fresh = syntax.line(key, value);
            changes.push(Change {
                added: true,
                line: fresh.clone(),
                removed: false,
            });
            kept.push(fresh);
        }
    }

    // The blank line that goes before the block is written again below.
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    let mut text = lines.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    if !kept.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(BEGIN);
        text.push('\n');
        text.push_str(&kept.join("\n"));
        text.push('\n');
        text.push_str(END);
        text.push('\n');
    }
    (text, changes)
}

/// The file without its block of rbm's, and the lines of that block.
fn split_block(text: &str) -> (String, String) {
    let Some(begin) = text.lines().position(|line| line.trim_end() == BEGIN) else {
        return (text.to_string(), String::new());
    };
    let lines: Vec<&str> = text.lines().collect();
    let end = lines
        .iter()
        .enumerate()
        .skip(begin)
        .find(|(_, line)| line.trim_end() == END)
        .map_or(lines.len(), |(index, _)| index);
    let mut outside = lines[..begin].join("\n");
    if begin > 0 {
        outside.push('\n');
    }
    let block = lines[begin + 1..end].join("\n");
    (outside, block)
}

/// The files to write: those of the machine, or those of the user.
pub(in crate::cli) fn files(options: &Options) -> CliResult<Vec<(PathBuf, Syntax)>> {
    if options.global {
        return Ok(vec![
            (PathBuf::from("/etc/profile"), Syntax::Shell),
            (PathBuf::from("/etc/environment"), Syntax::Environment),
        ]);
    }
    let account = current_account()?;
    let shells = Environment::probe(&account.login_shell);
    let installed = |shell| shells.installed.contains(&shell);
    let home = &account.home;
    let mut files = Vec::new();
    // bash reads .bash_profile, or when there is none .profile.
    let profile = ["bash_profile", "bash_login", "profile"]
        .iter()
        .map(|name| home.join(format!(".{name}")))
        .find(|path| path.exists())
        .unwrap_or_else(|| home.join(".profile"));
    for (shell, path, syntax) in [
        (CompletionShell::Bash, home.join(".bashrc"), Syntax::Shell),
        (CompletionShell::Bash, profile, Syntax::Shell),
        (CompletionShell::Zsh, home.join(".zshrc"), Syntax::Shell),
        (
            CompletionShell::Fish,
            // Where fish looks for it, as the completion install does.
            fish_config_file(account.config_home.as_deref(), home),
            Syntax::Fish,
        ),
    ] {
        if installed(shell) || path.exists() {
            files.push((path, syntax));
        }
    }
    Ok(files)
}

/// What the files say a variable is set to: the value where they agree, or
/// where only some of them have it; `None` where none does. Where they
/// disagree, the value of the first comes with the others after it, each by
/// its file, so that no one of them passes for what every file has.
pub(in crate::cli) fn current(variable: &str, files: &[(PathBuf, Syntax)]) -> Option<String> {
    let found: Vec<(String, String)> = files
        .iter()
        .filter_map(|(path, syntax)| {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            // A file that assigns it twice ends with the last one, as a shell does.
            text.lines()
                .filter_map(|line| syntax.value(line, variable))
                .next_back()
                .map(|value| (named(path), value))
        })
        .collect();
    let (_, value) = found.first()?;
    let elsewhere: Vec<String> = found[1..]
        .iter()
        .filter(|(_, other)| other != value)
        .map(|(file, other)| format!("{other} in {file}"))
        .collect();
    Some(if elsewhere.is_empty() {
        value.clone()
    } else {
        format!("{value} ({})", elsewhere.join(", "))
    })
}

/// A file by its name, as the one next to the others of its directory.
fn named(path: &std::path::Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

pub fn run(given: &[Option<Given>; 3], options: &Options, shell: &Shell) -> CliResult<()> {
    let [domain, rmw, localhost_only_given] = given;
    let nothing = domain.is_none() && rmw.is_none() && localhost_only_given.is_none();
    let mut assignments: Vec<(String, Option<String>)> = Vec::new();
    let mut confirmed: Vec<(String, String)> = Vec::new();
    if nothing {
        confirmed = DEFAULTS
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect();
    } else {
        for (flag, key, check) in [
            (
                domain,
                "ROS_DOMAIN_ID",
                domain_id as fn(&str) -> CliResult<String>,
            ),
            (rmw, "RMW_IMPLEMENTATION", resolve_rmw),
            (localhost_only_given, "ROS_LOCALHOST_ONLY", localhost_only),
        ] {
            let default = DEFAULTS
                .iter()
                .find(|(name, _)| *name == key)
                .map_or("", |(_, value)| *value)
                .to_string();
            match flag {
                Some(Given::Value(value)) => {
                    assignments.push((key.to_string(), Some(check(value)?)));
                }
                Some(Given::Bare) => confirmed.push((key.to_string(), default)),
                None => {}
            }
        }
    }
    // Before the first question: the answer would be asked for again as root,
    // whether for /etc or for a startup file that only root may write.
    check(options, shell)?;
    if !confirmed.is_empty() {
        let header = if nothing {
            "No flag was given. Their defaults will be written:"
        } else {
            "Flags without a value: their defaults will be written:"
        };
        shell.note(header.to_string());
        for (key, value) in &confirmed {
            shell.note(format!("  {key}={value}"));
        }
        if !Prompts::new(shell, options.force, options.dry_run).yes_no("Proceed?", true)? {
            shell.note("nothing was changed");
            return Ok(());
        }
    }
    assignments.extend(confirmed.into_iter().map(|(key, value)| (key, Some(value))));
    if write(&assignments, options, shell)? {
        if !options.dry_run {
            shell.note("open a new terminal for the change to take effect");
        }
    } else {
        shell.note("every file already has these values");
    }
    Ok(())
}

/// Root where it is needed, and a file only root may write: asked for before
/// the first question, as the answer would be asked for again as root.
pub(in crate::cli) fn check(options: &Options, shell: &Shell) -> CliResult<()> {
    if options.global && !options.dry_run {
        root::require(
            shell,
            CliError::with_help(
                "`rbm set ros2 --global` writes into /etc, which needs root",
                "rerun it with sudo",
            ),
        )?;
    }
    for (path, _) in files(options)? {
        super::require_writable(options, shell, &path)?;
    }
    Ok(())
}

/// The variables written into the startup files: each where its file has it
/// already, else in the block of rbm's; one without a value is taken out.
/// Whether anything was changed, or would be.
pub(in crate::cli) fn write(
    assignments: &[(String, Option<String>)],
    options: &Options,
    shell: &Shell,
) -> CliResult<bool> {
    check(options, shell)?;
    let files = files(options)?;
    let account = current_account().ok();
    let mut changed = false;
    for (path, syntax) in files {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let (fresh, changes) = updated(&text, assignments, syntax);
        if changes.is_empty() {
            shell.verbose_status("Unchanged", format!("{} already has them", path.display()));
            continue;
        }
        let changes = changes.iter().map(|change| {
            (
                if change.removed {
                    "unset"
                } else if change.added {
                    "add"
                } else {
                    "set"
                },
                change.line.clone(),
            )
        });
        changed |= rewrite(shell, options, account.as_ref(), &path, &fresh, changes)?;
    }
    Ok(changed)
}

/// A file with lines changed in it, when there are any: said to be planned
/// with each change, or written, as root for the user who asked. Whether it
/// was changed, or would be.
fn rewrite(
    shell: &Shell,
    options: &Options,
    account: Option<&Account>,
    path: &std::path::Path,
    fresh: &str,
    changes: impl IntoIterator<Item = (&'static str, String)>,
) -> CliResult<bool> {
    let changes = changes.into_iter().collect::<Vec<_>>();
    if changes.is_empty() {
        return Ok(false);
    }
    if options.dry_run {
        shell.status("Planned", path.display());
        for (verb, line) in &changes {
            shell.human(format!("      {verb}: {line}"));
        }
        return Ok(true);
    }
    if let Some(parent) = path.parent().filter(|parent| !parent.exists()) {
        std::fs::create_dir_all(parent).map_err(|error| {
            anyhow::Error::new(error).context(format!("could not create {}", parent.display()))
        })?;
    }
    std::fs::write(path, fresh).map_err(|error| {
        if error.kind() == std::io::ErrorKind::PermissionDenied {
            CliError::with_help(
                format!("cannot write {}", path.display()),
                "it needs root; rerun the command with sudo".to_string(),
            )
        } else {
            anyhow::Error::new(error)
                .context(format!("could not write {}", path.display()))
                .into()
        }
    })?;
    if let Some(owner) = account.and_then(|account| account.owner.as_ref())
        && is_root()
        && !options.global
    {
        // Written by root for the user who asked: the file is theirs.
        let _ = std::os::unix::fs::chown(path, Some(owner.uid), Some(owner.gid));
    }
    shell.status("Updated", path.display());
    Ok(true)
}

#[cfg(test)]
mod tests;
