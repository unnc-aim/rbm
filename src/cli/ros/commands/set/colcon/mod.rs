//! `rbm set colcon`: the options of `colcon build` written as the defaults of
//! this user, or of the whole machine.
//!
//! colcon reads one file of defaults: the one `COLCON_DEFAULTS_FILE` names,
//! else `defaults.yaml` under `~/.colcon`, and that is what the user level
//! writes. It has none for the whole machine, so `--global` writes one under
//! `/etc` and points the shells of the machine at it through the variable,
//! in the block of rbm's. What each flag takes is in [`values`]; how the file
//! is edited is in [`crate::cli::ros::colcon::defaults`].

pub(in crate::cli) mod values;

use indexmap::IndexMap;
use std::path::{Path, PathBuf};

use crate::cli::args::{ColconSettings, Options};
use crate::cli::completions::{Account, current_account};
use crate::cli::error::{CliError, CliResult};
use crate::cli::root;
use crate::cli::ros::colcon::defaults::{self, Edit, MACHINE, Unreadable, VARIABLE};
use crate::cli::ros::yaml::Value;
use crate::cli::shell::Shell;

use super::{Syntax, rewrite, updated};

pub fn run(settings: &ColconSettings, options: &Options, shell: &Shell) -> CliResult<()> {
    let wanted = values::entries(settings)?;
    // Without a flag, what is set is shown.
    if wanted.is_empty() {
        return show(options, shell);
    }
    if !write(&wanted, options, shell)? && !options.dry_run {
        let path = defaults::read_from(&current_account()?.home);
        shell.note(format!("{} already has these defaults", path.display()));
    }
    Ok(())
}

/// Root where it is needed, and a file only root may write: asked for before
/// the panel of `rbm set` opens, as the answer would be asked for again as
/// root. Where this shell reads the defaults of the machine, that is said.
pub(in crate::cli) fn check(options: &Options, shell: &Shell) -> CliResult<()> {
    if options.global {
        if !options.dry_run {
            root::require(
                shell,
                CliError::with_help(
                    "`rbm set colcon --global` writes into /etc, which needs root",
                    "rerun it with sudo",
                ),
            )?;
        }
        return Ok(());
    }
    let path = defaults::read_from(&current_account()?.home);
    // The file of the machine is root's to write, and every user's.
    if path == Path::new(MACHINE) {
        return Err(CliError::with_help(
            format!(
                "this shell reads the defaults of the machine from {}",
                path.display()
            ),
            format!("run `rbm set colcon --global`, or point {VARIABLE} at a file of your own"),
        ));
    }
    super::super::require_writable(options, shell, &path)
}

/// What the file of the scope has set for `colcon build` now: its `build`
/// block, empty where there is none. A file colcon cannot read is refused
/// here, as it is when something is written into it.
pub(in crate::cli) fn set_now(options: &Options) -> CliResult<IndexMap<String, Value>> {
    let path = file(options)?;
    let document = Value::parse(&read(&path)?)
        .map_err(Unreadable::from)
        .map_err(|unreadable| refused(&path, unreadable))?;
    Ok(document.build().cloned().unwrap_or_default())
}

/// The file of defaults this shell reads, or with `--global` that of the machine.
fn file(options: &Options) -> CliResult<PathBuf> {
    if options.global {
        return Ok(PathBuf::from(MACHINE));
    }
    Ok(defaults::read_from(&current_account()?.home))
}

/// The options written into the file of defaults, this user's or with
/// `--global` the machine's. Whether anything was changed, or would be.
pub(in crate::cli) fn write(
    wanted: &[(String, Option<Value>)],
    options: &Options,
    shell: &Shell,
) -> CliResult<bool> {
    check(options, shell)?;
    let account = current_account().ok();
    if options.global {
        machine(wanted, options, account.as_ref(), shell)
    } else {
        let path = defaults::read_from(&current_account()?.home);
        write_file(&path, wanted, options, account.as_ref(), shell)
    }
}

/// `--global`: the file under `/etc`, and the shells of the machine pointed
/// at it.
fn machine(
    wanted: &[(String, Option<Value>)],
    options: &Options,
    account: Option<&Account>,
    shell: &Shell,
) -> CliResult<bool> {
    let path = Path::new(MACHINE);
    let mut changed = write_file(path, wanted, options, account, shell)?;
    // colcon has no file for the whole machine: the shells are pointed at the
    // one under /etc.
    for (path, syntax) in [
        (Path::new("/etc/profile"), Syntax::Shell),
        (Path::new("/etc/environment"), Syntax::Environment),
    ] {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let (fresh, changes) = updated(
            &text,
            &[(VARIABLE.to_string(), Some(MACHINE.to_string()))],
            syntax,
        );
        let changes = changes
            .iter()
            .map(|change| {
                (
                    if change.added { "add" } else { "set" },
                    change.line.clone(),
                )
            })
            .collect::<Vec<_>>();
        changed |= rewrite(shell, options, account, path, &fresh, changes)?;
    }
    Ok(changed)
}

/// The file with the options written into its `build` block, as colcon reads
/// it. Whether it was changed, or would be.
fn write_file(
    path: &Path,
    wanted: &[(String, Option<Value>)],
    options: &Options,
    account: Option<&Account>,
    shell: &Shell,
) -> CliResult<bool> {
    let (fresh, edits) =
        defaults::updated(&read(path)?, wanted).map_err(|unreadable| refused(path, unreadable))?;
    // Said as the options are on a command line, with their dashes.
    let changes = edits
        .iter()
        .map(|edit| match edit {
            Edit::Add(line) => ("add", format!("--{line}")),
            Edit::Set(line) => ("set", format!("--{line}")),
            Edit::Remove(option) => ("unset", format!("--{option}")),
        })
        .collect::<Vec<_>>();
    rewrite(shell, options, account, path, &fresh, changes)
}

/// What the file has set for `colcon build` now, as `rbm set colcon` would be
/// typed to write it.
fn show(options: &Options, shell: &Shell) -> CliResult<()> {
    let path = file(options)?;
    let document = Value::parse(&read(&path)?)
        .map_err(Unreadable::from)
        .map_err(|unreadable| refused(&path, unreadable))?;
    let Some(block) = document.build().filter(|block| !block.is_empty()) else {
        shell.result(format!(
            "no defaults for colcon build in {}",
            path.display()
        ));
        return Ok(());
    };
    shell.result(path.display());
    for (option, value) in block {
        shell.result(format!("  {}", values::typed(option, value)));
    }
    Ok(())
}

/// The file as it is; no file yet is a file with nothing in it.
fn read(path: &Path) -> CliResult<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(anyhow::Error::new(error)
            .context(format!("could not read {}", path.display()))
            .into()),
    }
}

/// A file that cannot be read as the defaults of colcon: colcon would skip
/// what is written into it.
fn refused(path: &Path, unreadable: Unreadable) -> CliError {
    // What the parser says of a broken file, in its first line.
    let reason = match unreadable {
        Unreadable::Broken(message) => message
            .lines()
            .next()
            .unwrap_or_default()
            .trim_start_matches("error: ")
            .to_string(),
        Unreadable::NotAVerb => "it is not a mapping of verbs".to_string(),
    };
    CliError::with_help(
        format!(
            "{} cannot be read as the defaults of colcon: {reason}",
            path.display()
        ),
        format!("fix it by hand, or point {VARIABLE} at another file"),
    )
}
