//! `rbm set`: writing the ROS DDS environment into the files a shell reads.
//!
//! Only the variables asked for are written. A flag given without a value, or
//! no flag at all, takes its default after a confirmation, as the earlier tool
//! did. An assignment that a file already has is changed where it is; the
//! rest goes into one block of rbm's at the end of the file.

use std::path::PathBuf;

use crate::cli::args::{CompletionShell, Given, Options};
use crate::cli::completions::{Environment, current_account, is_root};
use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::prompt::Prompts;
use crate::cli::shell::Shell;

/// The block rbm keeps in a startup file.
const BEGIN: &str = "# >>> rbm ROS environment >>>";
const END: &str = "# <<< rbm ROS environment <<<";

/// The defaults of the three flags.
const DEFAULTS: [(&str, &str); 3] = [
    ("ROS_DOMAIN_ID", "0"),
    ("RMW_IMPLEMENTATION", "rmw_cyclonedds_cpp"),
    ("ROS_LOCALHOST_ONLY", "1"),
];

/// Short names of the middleware ROS 2 ships with.
const RMW: [(&str, &str); 2] = [
    ("cyclonedds", "rmw_cyclonedds_cpp"),
    ("fastrtps", "rmw_fastrtps_cpp"),
];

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

/// Whether `text` looks like a variable name.
fn is_variable_name(text: &str) -> bool {
    let mut characters = text.chars();
    characters
        .next()
        .is_some_and(|character| character.is_ascii_alphabetic() || character == '_')
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// One setting changed or added in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// Whether the line is new in that file.
    pub added: bool,
    pub line: String,
}

/// `text` with every variable of `assignments` set, in the spelling of
/// `syntax`, and what was changed.
///
/// An assignment the file already has is changed where it is. What it lacks
/// goes into the block of rbm's, which also gives up a variable the file
/// assigns elsewhere now: one place per variable, as a shell would have it.
pub fn updated(
    text: &str,
    assignments: &[(String, String)],
    syntax: Syntax,
) -> (String, Vec<Change>) {
    let (outside, block) = split_block(text);
    let mut changes = Vec::new();
    let asked = |key: &str| assignments.iter().find(|(asked, _)| asked == key);

    let mut lines: Vec<String> = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for line in outside.lines() {
        match syntax.variable(line).and_then(asked) {
            Some((key, value)) => {
                let fresh = syntax.line(key, value);
                if fresh != line {
                    changes.push(Change {
                        added: false,
                        line: fresh.clone(),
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
            // Assigned elsewhere in the file now: the block lets it go.
            Some((key, _)) if seen.contains(&key.as_str()) => {}
            Some((key, value)) => {
                let fresh = syntax.line(key, value);
                if fresh != line {
                    changes.push(Change {
                        added: true,
                        line: fresh.clone(),
                    });
                }
                kept.push(fresh);
            }
            None => kept.push(line.to_string()),
        }
    }
    for (key, value) in assignments {
        let held = block
            .lines()
            .any(|line| syntax.variable(line) == Some(key.as_str()));
        if !seen.contains(&key.as_str()) && !held {
            let fresh = syntax.line(key, value);
            changes.push(Change {
                added: true,
                line: fresh.clone(),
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

/// The middleware identifier a name stands for.
fn resolve_rmw(value: &str) -> CliResult<String> {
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

fn domain_id(value: &str) -> CliResult<String> {
    // Above 232 the participants of a domain no longer fit in the ports.
    match value.parse::<u16>() {
        Ok(number @ 0..=232) => Ok(number.to_string()),
        _ => Err(CliError::failure(format!(
            "'{value}' is not a ROS domain id: a number from 0 to 232"
        ))),
    }
}

fn localhost_only(value: &str) -> CliResult<String> {
    match value {
        "0" | "1" => Ok(value.to_string()),
        _ => Err(CliError::failure(format!(
            "'{value}' is not ROS_LOCALHOST_ONLY: 0 or 1"
        ))),
    }
}

/// The files to write: those of the machine, or those of the user.
fn files(options: &Options) -> CliResult<Vec<(PathBuf, Syntax)>> {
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
            home.join(".config/fish/config.fish"),
            Syntax::Fish,
        ),
    ] {
        if installed(shell) || path.exists() {
            files.push((path, syntax));
        }
    }
    Ok(files)
}

pub fn run(given: &[Option<Given>; 3], options: &Options, shell: &Shell) -> CliResult<()> {
    let [domain, rmw, localhost_only_given] = given;
    let nothing = domain.is_none() && rmw.is_none() && localhost_only_given.is_none();
    let mut assignments: Vec<(String, String)> = Vec::new();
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
                Some(Given::Value(value)) => assignments.push((key.to_string(), check(value)?)),
                Some(Given::Bare) => confirmed.push((key.to_string(), default)),
                None => {}
            }
        }
    }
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
        if !Prompts::new(shell, options.force, options.dry_run).yes_no("Proceed?", true) {
            shell.note("nothing was changed");
            return Ok(());
        }
    }
    assignments.extend(confirmed);

    if options.global && !options.dry_run && !is_root() {
        return Err(CliError::with_help(
            "`rbm set --global` writes into /etc, which needs root",
            "rerun it with sudo".to_string(),
        ));
    }
    let account = current_account().ok();
    let mut changed = 0;
    for (path, syntax) in files(options)? {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let (fresh, changes) = updated(&text, &assignments, syntax);
        if changes.is_empty() {
            shell.verbose_status("Unchanged", format!("{} already has them", path.display()));
            continue;
        }
        if options.dry_run {
            shell.status("Planned", path.display());
            for change in &changes {
                let verb = if change.added { "add" } else { "set" };
                shell.human(format!("      {verb}: {}", change.line));
            }
            changed += 1;
            continue;
        }
        if let Some(parent) = path.parent().filter(|parent| !parent.exists()) {
            std::fs::create_dir_all(parent).map_err(|error| {
                anyhow::Error::new(error).context(format!("could not create {}", parent.display()))
            })?;
        }
        std::fs::write(&path, &fresh).map_err(|error| {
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
        if let Some(owner) = account.as_ref().and_then(|account| account.owner.as_ref())
            && is_root()
            && !options.global
        {
            // Written by root for the user who asked: the file is theirs.
            let _ = std::os::unix::fs::chown(&path, Some(owner.uid), Some(owner.gid));
        }
        shell.status("Updated", path.display());
        changed += 1;
    }
    if changed == 0 {
        shell.note("every file already has these values");
    } else if !options.dry_run {
        shell.note("open a new terminal for the change to take effect");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(text: &str, assignments: &[(&str, &str)], syntax: Syntax) -> (String, Vec<Change>) {
        let assignments: Vec<(String, String)> = assignments
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect();
        updated(text, &assignments, syntax)
    }

    #[test]
    fn an_assignment_elsewhere_in_the_file_is_changed_where_it_is() {
        let (text, changes) = set(
            "# ros\nexport ROS_DOMAIN_ID=0\nexport PATH=$PATH:/opt/ros/jazzy/bin\nROS_LOCALHOST_ONLY=0 # keep it local\n",
            &[("ROS_DOMAIN_ID", "42")],
            Syntax::Shell,
        );
        assert_eq!(
            "# ros\nexport ROS_DOMAIN_ID=42\nexport PATH=$PATH:/opt/ros/jazzy/bin\nROS_LOCALHOST_ONLY=0 # keep it local\n",
            text
        );
        assert_eq!(
            vec![Change {
                added: false,
                line: "export ROS_DOMAIN_ID=42".to_string()
            }],
            changes
        );
    }

    #[test]
    fn what_the_file_lacks_goes_into_a_block_at_its_end_and_stays_there() {
        let (text, changes) = set(
            "# my rc\nexport EDITOR=vim\n",
            &[
                ("ROS_DOMAIN_ID", "42"),
                ("RMW_IMPLEMENTATION", "rmw_cyclonedds_cpp"),
            ],
            Syntax::Shell,
        );
        assert_eq!(
            format!(
                "# my rc\nexport EDITOR=vim\n\n{BEGIN}\nexport ROS_DOMAIN_ID=42\nexport RMW_IMPLEMENTATION=rmw_cyclonedds_cpp\n{END}\n"
            ),
            text
        );
        assert_eq!(2, changes.iter().filter(|change| change.added).count());

        // Running it again changes nothing.
        let (again, changes) = set(
            &text,
            &[
                ("ROS_DOMAIN_ID", "42"),
                ("RMW_IMPLEMENTATION", "rmw_cyclonedds_cpp"),
            ],
            Syntax::Shell,
        );
        assert_eq!(text, again);
        assert!(changes.is_empty());

        // Another variable joins the block, and the block gives up a variable
        // that the file now assigns elsewhere.
        let (text, _) = set(&text, &[("ROS_LOCALHOST_ONLY", "1")], Syntax::Shell);
        assert_eq!(
            format!(
                "# my rc\nexport EDITOR=vim\n\n{BEGIN}\nexport ROS_DOMAIN_ID=42\nexport RMW_IMPLEMENTATION=rmw_cyclonedds_cpp\nexport ROS_LOCALHOST_ONLY=1\n{END}\n"
            ),
            text
        );
        let (text, _) = set(
            &text,
            &[
                ("ROS_DOMAIN_ID", "42"),
                ("RMW_IMPLEMENTATION", "rmw_fastrtps_cpp"),
                ("ROS_LOCALHOST_ONLY", "1"),
            ],
            Syntax::Shell,
        );
        assert_eq!(
            format!(
                "# my rc\nexport EDITOR=vim\n\n{BEGIN}\nexport ROS_DOMAIN_ID=42\nexport RMW_IMPLEMENTATION=rmw_fastrtps_cpp\nexport ROS_LOCALHOST_ONLY=1\n{END}\n"
            ),
            text
        );
    }

    #[test]
    fn an_empty_file_gets_the_block_and_nothing_else() {
        let (text, _) = set("", &[("ROS_DOMAIN_ID", "42")], Syntax::Shell);
        assert_eq!(format!("{BEGIN}\nexport ROS_DOMAIN_ID=42\n{END}\n"), text);
    }

    #[test]
    fn a_variable_the_file_assigns_outside_the_block_leaves_it() {
        let text = format!(
            "export ROS_DOMAIN_ID=7\n\n{BEGIN}\nexport ROS_DOMAIN_ID=0\nexport ROS_LOCALHOST_ONLY=1\n{END}\n"
        );
        let (text, _) = set(&text, &[("ROS_DOMAIN_ID", "7")], Syntax::Shell);
        assert_eq!(
            format!("export ROS_DOMAIN_ID=7\n\n{BEGIN}\nexport ROS_LOCALHOST_ONLY=1\n{END}\n"),
            text
        );
    }

    #[test]
    fn environment_and_fish_files_spell_it_their_way() {
        let (text, _) = set(
            "PATH=/usr/bin\n",
            &[("ROS_DOMAIN_ID", "42")],
            Syntax::Environment,
        );
        assert_eq!(
            format!("PATH=/usr/bin\n\n{BEGIN}\nROS_DOMAIN_ID=42\n{END}\n"),
            text
        );
        let (text, _) = set(
            "",
            &[("RMW_IMPLEMENTATION", "rmw_fastrtps_cpp")],
            Syntax::Fish,
        );
        assert_eq!(
            format!("{BEGIN}\nset -gx RMW_IMPLEMENTATION rmw_fastrtps_cpp\n{END}\n"),
            text
        );
        // Existing lines in either spelling are found.
        let (text, _) = set(
            "ROS_DOMAIN_ID = 0\n",
            &[("ROS_DOMAIN_ID", "1")],
            Syntax::Environment,
        );
        assert!(text.starts_with("ROS_DOMAIN_ID=1\n"), "{text}");
        let (text, _) = set(
            "set -gx ROS_DOMAIN_ID 0\nset -U something\n",
            &[("ROS_DOMAIN_ID", "1")],
            Syntax::Fish,
        );
        assert_eq!("set -gx ROS_DOMAIN_ID 1\nset -U something\n", text);
        assert_eq!(
            Some("A_B"),
            Syntax::Environment.variable("  export A_B=\"x\" # c")
        );
        assert_eq!(None, Syntax::Shell.variable("# export A_B=x"));
        assert_eq!(None, Syntax::Shell.variable("export A-B=x"));
    }

    fn value(result: CliResult<String>) -> Option<String> {
        result.ok()
    }

    #[test]
    fn values_are_checked_before_anything_is_written() {
        assert_eq!(Some("42".to_string()), value(domain_id("42")));
        assert_eq!(None, value(domain_id("300")));
        assert_eq!(None, value(domain_id("x")));
        assert_eq!(
            Some("rmw_fastrtps_cpp".to_string()),
            value(resolve_rmw("fastrtps"))
        );
        assert_eq!(
            Some("rmw_cyclonedds_cpp".to_string()),
            value(resolve_rmw("cyclonedds"))
        );
        assert_eq!(
            Some("rmw_zenoh_cpp".to_string()),
            value(resolve_rmw("rmw_zenoh_cpp"))
        );
        assert_eq!(None, value(resolve_rmw("zenoh")));
        assert_eq!(Some("1".to_string()), value(localhost_only("1")));
        assert_eq!(None, value(localhost_only("yes")));
    }
}
