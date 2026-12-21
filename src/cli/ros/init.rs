//! Creating `rbm.toml` for a workspace: from what the machine has, or from
//! the `ros2_services.yaml` of `ros2-systemd-manager` when there is one.
//!
//! Inside a workspace already, the new file joins it: the question is asked
//! once, and the directory is registered in the `submodules` of the file above.

use std::path::{Path, PathBuf};

use crate::cli::args::Options;
use crate::cli::completions::{current_account, is_root};
use crate::cli::error::{CliError, CliResult};
use crate::cli::ros::config::{FILE_NAME, SYSTEM_FILE, Workspace};
use crate::cli::ros::distro::{Distro, Generation, ROS_ROOT};
use crate::cli::ros::edit;
use crate::cli::ros::legacy::{self, LEGACY_FILE};
use crate::cli::ros::prompt::Prompts;
use crate::cli::shell::Shell;

pub fn run(options: &Options, shell: &Shell) -> CliResult<()> {
    let prompts = Prompts::new(shell, options.force, options.dry_run);
    let identity = Identity::current()?;
    let target = target(options, &identity)?;
    let directory = target.parent().unwrap_or(Path::new(".")).to_path_buf();
    if target.is_file() && !options.force {
        return Err(CliError::with_help(
            format!("{} already exists", target.display()),
            "edit it, or rerun with `--force` to write it again".to_string(),
        ));
    }

    // From the file of the earlier tool, when that is what is wanted.
    let content = match legacy::read(&target.with_file_name(LEGACY_FILE))? {
        Some(legacy)
            if prompts.yes_no(
                &format!(
                    "{LEGACY_FILE} is here, from ros2-systemd-manager; turn it into {FILE_NAME}?"
                ),
                true,
            ) =>
        {
            legacy::to_toml(&legacy, &directory)
        }
        _ => template(
            &identity,
            Distro::pick(
                &Distro::installed(Path::new(ROS_ROOT)),
                None,
                Distro::from_environment(Path::new(ROS_ROOT)),
            )
            .as_ref(),
            std::env::var("ROS_DOMAIN_ID").ok().as_deref(),
        ),
    };
    if let Err(error) = Workspace::parse(&directory, &target, &content) {
        // rbm wrote the file itself.
        return Err(CliError::failure(format!(
            "the new {} would not read back: {}",
            target.display(),
            error.message
        )));
    }

    // Inside a workspace already: a file here joins it, when agreed.
    let mut registered = None;
    let nested = options.config.is_none() && !options.user && !options.global && !target.exists();
    if let (true, Some((above, relative))) = (nested, enclosing(&directory)?) {
        let question = format!(
            "This directory is inside the workspace of {}; register it there?",
            above.display()
        );
        if prompts.yes_no(&question, true) {
            registered = Some((above, relative));
        }
    }

    if options.dry_run {
        shell.status("Planned", format!("write {}", target.display()));
        if let Some((above, _)) = &registered {
            shell.status(
                "Planned",
                format!("register this directory in {}", above.display()),
            );
        }
        return Ok(());
    }
    if options.global && !is_root() {
        return Err(CliError::with_help(
            format!("`rbm init --global` writes {SYSTEM_FILE}, which needs root"),
            "rerun it with sudo".to_string(),
        ));
    }
    if let Some(parent) = target.parent().filter(|parent| !parent.exists()) {
        std::fs::create_dir_all(parent).map_err(|error| {
            anyhow::Error::new(error).context(format!("could not create {}", parent.display()))
        })?;
    }
    std::fs::write(&target, &content).map_err(|error| {
        anyhow::Error::new(error).context(format!("could not write {}", target.display()))
    })?;
    if let Some((uid, gid)) = identity.owner.filter(|_| is_root()) {
        // Written by root for the user who asked: the file is theirs.
        let _ = std::os::unix::fs::chown(&target, Some(uid), Some(gid));
    }
    shell.status("Created", target.display());
    if let Some((above, relative)) = registered {
        let written = edit::register_submodule(&above, &relative)
            .map_err(|error| CliError::failure(error.to_string()))?;
        if written {
            shell.status("Registered", format!("{relative} in {}", above.display()));
        } else {
            shell.verbose_status(
                "Registered",
                format!("{relative} in {} already", above.display()),
            );
        }
    }
    shell.note("add services with `rbm add`, then start them with `sudo rbm apply`");
    Ok(())
}

/// The file to write: the one selected, or `rbm.toml` in the current directory.
fn target(options: &Options, identity: &Identity) -> CliResult<PathBuf> {
    if let Some(path) = &options.config {
        return Ok(path.clone());
    }
    if options.global {
        return Ok(PathBuf::from(SYSTEM_FILE));
    }
    if options.user {
        return Ok(identity.home.join(FILE_NAME));
    }
    let current = std::env::current_dir().map_err(|error| {
        anyhow::Error::new(error).context("could not find the current directory")
    })?;
    Ok(current.join(FILE_NAME))
}

/// The workspace above `directory`, and `directory` as its `submodules` entry.
fn enclosing(directory: &Path) -> CliResult<Option<(PathBuf, String)>> {
    let Some(above) = Workspace::above(directory)? else {
        return Ok(None);
    };
    let absolute = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let relative = absolute(directory)
        .strip_prefix(absolute(&above.directory))
        .map(|relative| relative.to_string_lossy().into_owned())
        .map_err(|_| {
            CliError::failure(format!(
                "{} is not below {}",
                directory.display(),
                above.directory.display()
            ))
        })?;
    Ok(Some((above.path, relative)))
}

/// Who the services of a new file run as: whoever runs rbm, and the user who
/// asked for root when root runs it.
struct Identity {
    user: String,
    group: String,
    home: PathBuf,
    /// The user who asked for root, when root is running.
    owner: Option<(u32, u32)>,
}

impl Identity {
    fn current() -> CliResult<Self> {
        let account = current_account()?;
        let owner = account.owner.map(|owner| (owner.uid, owner.gid));
        let (uid, gid) = owner.unwrap_or((uzers::get_effective_uid(), uzers::get_effective_gid()));
        let user = uzers::get_user_by_uid(uid)
            .map(|user| user.name().to_string_lossy().into_owned())
            .unwrap_or_else(|| uid.to_string());
        let group = uzers::get_group_by_gid(gid)
            .map(|group| group.name().to_string_lossy().into_owned())
            .unwrap_or_else(|| gid.to_string());
        Ok(Identity {
            user,
            group,
            home: account.home,
            owner,
        })
    }
}

/// A new file: how the services will run, and nothing running yet.
fn template(identity: &Identity, distro: Option<&Distro>, domain: Option<&str>) -> String {
    // catkin builds a ROS 1 workspace into `devel`, colcon a ROS 2 one into
    // `install`; and nothing in ROS 1 runs before a master does.
    let ros1 = distro.is_some_and(|distro| distro.generation == Generation::Ros1);
    let setup = match distro {
        Some(distro) => format!(
            "setup = [{}, {}]",
            string(&distro.setup_script().to_string_lossy()),
            string(if ros1 {
                "devel/setup.bash"
            } else {
                "install/setup.bash"
            })
        ),
        None => "# setup = [\"/opt/ros/jazzy/setup.bash\", \"install/setup.bash\"]".to_string(),
    };
    // A domain is what ROS 2 networks are told apart by; ROS 1 is told
    // where to find a machine.
    let (example, domain) = match (domain, ros1) {
        (_, true) => (
            " For example ROS_IP = 192.168.1.10, for other machines to find this one.".to_string(),
            String::new(),
        ),
        (Some(domain), false) => (String::new(), format!("ROS_DOMAIN_ID = {domain}\n")),
        (None, false) => (
            " For example ROS_DOMAIN_ID = 0, to tell networks apart.".to_string(),
            String::new(),
        ),
    };
    let master = if ros1 {
        "# ROS 1 needs a master before anything else runs.\n\
         # [[service]]\n# name = \"roscore\"\n# command = \"roscore\"\n#\n"
    } else {
        ""
    };
    let (launch, requires) = if ros1 {
        ("roslaunch robot_bringup robot.launch", "roscore")
    } else {
        ("ros2 launch robot_bringup robot.launch.py", "power")
    };
    format!(
        r#"# Services of this workspace as systemd units. The file covers everything
# below this directory, and `rbm` works on the nearest one.
#
#   rbm add          add services by looking into the packages of the workspace
#   sudo rbm apply   write the unit files, start the services, start them on boot
#   rbm status       see what the services are doing
#
# A service is a [[service]] table at the end of this file, and becomes
# <name>.service. Everything but name and command is optional:
#
{master}# [[service]]
# name = "bringup"
# command = "{launch}"
# description = "What it does, as systemd shows it"
# # Units that must be up first; services of this file.
# requires = ["{requires}"]
# # Lines for the [Service] section, as systemd takes them.
# options = ["CPUAffinity=2 3"]
# # How systemd restarts this one, in place of [runtime].
# restart = "always"
# restart_sec = 10
# # Where it runs, and where relative `setup` paths start; this directory.
# dir = "."
# # Started only when named, and not on boot.
# start = "manual"
# # Stopped, disabled or removed only when named.
# stop = "manual"
# # Start on boot, which is the default.
# enable = true
#
# Directories below this one that have an rbm.toml of their own, at any depth:
# the commands run here cover them too.
# submodules = ["perception", "src/driver_ws"]

# How the services run, unless one of them says otherwise. A service sets
# user, group, home, setup, restart or restart_sec of its own.
[runtime]
user = {user}
group = {group}
home = {home}
shell = "/bin/bash"
restart = "on-failure"
restart_sec = 3
# Scripts a shell sources before it runs a command; relative to this directory.
{setup}

# Environment variables for every service. A service adds its own with
# environment = {{ KEY = "value" }}.{example}
[environment]
{domain}"#,
        user = string(&identity.user),
        group = string(&identity.group),
        home = string(&identity.home.to_string_lossy()),
    )
}

/// A string as TOML writes it.
pub(super) fn string(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for character in text.chars() {
        match character {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\n' => quoted.push_str("\\n"),
            '\t' => quoted.push_str("\\t"),
            character => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

/// A list of strings as TOML writes it.
pub(super) fn list(items: &[String]) -> String {
    items
        .iter()
        .map(|item| string(item))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity() -> Identity {
        Identity {
            user: "ros".to_string(),
            group: "robots".to_string(),
            home: PathBuf::from("/home/ros"),
            owner: None,
        }
    }

    /// A distribution as `rbm init` would find it, whether or not it is here.
    fn distro(name: &str, generation: Generation) -> Distro {
        Distro {
            name: name.to_string(),
            prefix: Path::new(ROS_ROOT).join(name),
            generation,
        }
    }

    #[test]
    fn a_new_file_reads_back_with_what_the_machine_has() {
        let content = template(
            &identity(),
            Some(&distro("jazzy", Generation::Ros2)),
            Some("42"),
        );
        Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), &content).unwrap();
        assert!(
            content.contains("user = \"ros\"\ngroup = \"robots\"\nhome = \"/home/ros\"\n"),
            "{content}"
        );
        // The domain the shell already has goes in as it is.
        assert!(
            content.contains("[environment]\nROS_DOMAIN_ID = 42\n"),
            "{content}"
        );
        assert!(
            content.contains("setup = [\"/opt/ros/jazzy/setup.bash\", \"install/setup.bash\"]"),
            "{content}"
        );
        assert!(content.contains("# command = \"ros2 launch robot_bringup robot.launch.py\""));
        assert!(!content.contains("roscore"), "{content}");
    }

    #[test]
    fn a_ros1_distribution_gets_a_devel_space_and_a_master() {
        let content = template(
            &identity(),
            Some(&distro("noetic", Generation::Ros1)),
            Some("42"),
        );
        Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), &content).unwrap();
        assert!(
            content.contains("setup = [\"/opt/ros/noetic/setup.bash\", \"devel/setup.bash\"]"),
            "{content}"
        );
        // A domain is ROS 2's; ROS 1 is told where to find the master.
        assert!(
            content.contains("For example ROS_IP = 192.168.1.10"),
            "{content}"
        );
        assert!(!content.contains("ROS_DOMAIN_ID"), "{content}");
        // Nothing but services get appended after an empty table.
        assert!(content.ends_with("[environment]\n"), "{content}");
        assert!(content.contains("# command = \"roscore\""), "{content}");
        assert!(
            content.contains("# command = \"roslaunch robot_bringup robot.launch\""),
            "{content}"
        );
        assert!(content.contains("# requires = [\"roscore\"]"), "{content}");
    }

    #[test]
    fn without_a_distribution_the_setup_line_is_left_as_an_example() {
        let content = template(&identity(), None, None);
        Workspace::parse(Path::new("/ws"), Path::new("/ws/rbm.toml"), &content).unwrap();
        assert!(content.contains("# setup = ["), "{content}");
        assert!(
            content.contains("For example ROS_DOMAIN_ID = 0"),
            "{content}"
        );
    }
}
