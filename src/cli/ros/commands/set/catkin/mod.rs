//! `rbm set catkin`: the configuration of catkin_tools in one workspace, as
//! `catkin config` keeps it: `config.yaml` of the active profile under
//! `.catkin_tools` in the root of the workspace, which is where the nearest
//! `rbm.toml` is, or the directory of the one `--config` names. catkin has no
//! file for a user or for the whole machine, so neither `--user` nor
//! `--global` is taken. What each flag writes is in [`values`]; how the file
//! is read and written is in [`crate::cli::ros::catkin`].

pub(in crate::cli) mod values;

use crate::cli::args::{CatkinSettings, Options};
use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::catkin::config::{self, Config, Unreadable};
use crate::cli::ros::catkin::options;
use crate::cli::ros::yaml::Value;
use crate::cli::shell::Shell;

use super::rewrite;

pub fn run(settings: &CatkinSettings, options: &Options, shell: &Shell) -> CliResult<()> {
    let workspace = super::super::selected(options, shell).map_err(|error| {
        // With no file named, the nearest one is looked for: there is no
        // file of a user's or of the machine to fall back on.
        if options.config.is_none() {
            error.help(
                "run `rbm init` here to create one, or name one with `--config FILE`".to_string(),
            )
        } else {
            error
        }
    })?;
    let config = Config::at(&workspace.directory).map_err(|unreadable| {
        refused(
            &workspace
                .directory
                .join(config::DIRECTORY)
                .join(config::PROFILES)
                .join(config::ACTIVE),
            unreadable,
        )
    })?;
    let wanted = values::entries(settings)?;
    // Without a flag, what is set is shown.
    if wanted.is_empty() {
        return show(&config, shell);
    }
    if !write(&config, &wanted, options, shell)? && !options.dry_run {
        shell.note(format!(
            "{} already has these settings",
            config.path().display()
        ));
    }
    Ok(())
}

/// The keys written into the file of the active profile, as catkin writes
/// it. Whether anything was changed, or would be.
fn write(
    config: &Config,
    wanted: &[(String, Value)],
    options: &Options,
    shell: &Shell,
) -> CliResult<bool> {
    let (fresh, changes) = config
        .updated(wanted)
        .map_err(|unreadable| refused(&config.path(), unreadable))?;
    let changes = changes
        .iter()
        .map(|(key, value)| ("set", Value::line(key, value)))
        .collect::<Vec<_>>();
    if !changes.is_empty() && !options.dry_run {
        scaffold(config)?;
    }
    rewrite(shell, options, None, &config.path(), &fresh, changes)
}

/// What catkin keeps beside the file, where there is none of it yet: a marker
/// that keeps the package crawlers out of the directory, and the file that
/// names the active profile. catkin adds the rest itself.
fn scaffold(config: &Config) -> CliResult<()> {
    let root = config.directory.join(config::DIRECTORY);
    for (path, text) in [
        (root.join(config::IGNORE), String::new()),
        (
            root.join(config::PROFILES).join(config::ACTIVE),
            format!("active: {}\n", config.profile),
        ),
    ] {
        if path.exists() {
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                anyhow::Error::new(error).context(format!("could not create {}", parent.display()))
            })?;
        }
        std::fs::write(&path, text).map_err(|error| {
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
    }
    Ok(())
}

/// What the file has set, as `rbm set catkin` would be typed to write it:
/// only what differs from what catkin starts with.
fn show(config: &Config, shell: &Shell) -> CliResult<()> {
    let path = config.path();
    if !path.exists() {
        shell.result(format!(
            "no configuration of catkin in {}",
            config.directory.display()
        ));
        return Ok(());
    }
    let map = config
        .read()
        .map_err(|unreadable| refused(&path, unreadable))?;
    let set = map
        .iter()
        .filter(|(key, value)| options::named(key).is_none_or(|key| **value != key.default()))
        .collect::<Vec<_>>();
    if set.is_empty() {
        shell.result(format!(
            "nothing set for catkin build in {}",
            path.display()
        ));
        return Ok(());
    }
    shell.result(path.display());
    for (key, value) in set {
        shell.result(format!("  {}", values::typed(key, value)));
    }
    Ok(())
}

/// A file that cannot be read as the configuration of catkin: catkin would
/// stop at it.
fn refused(path: &std::path::Path, unreadable: Unreadable) -> CliError {
    let reason = match unreadable {
        Unreadable::Broken(message) => message
            .lines()
            .next()
            .unwrap_or_default()
            .trim_start_matches("error: ")
            .to_string(),
        Unreadable::NotAConfig => "it is not a mapping of keys".to_string(),
    };
    CliError::with_help(
        format!(
            "{} cannot be read as the configuration of catkin: {reason}",
            path.display()
        ),
        "fix it by hand, or take the file away for catkin to write it again".to_string(),
    )
}
